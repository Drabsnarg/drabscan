//! Icons, thumbnails, and what a chosen file holds, fetched on a thread of their
//! own so that a slow drive never holds up the window. Files are only ever read,
//! never run, and one stored online only is left alone.

use crate::still::{No, still};
use drabscan::media::details::{Details, of_file};
use drabscan::volumes::Volumes;
use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

/// Something to be fetched.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Want {
    /// The system's icon for a kind of file. Nothing on any drive is read.
    Kind { extension: String, folder: bool },
    // These read the file. On a network drive that is done only for a file the
    // person clicked, which the last field of the last three says.
    /// The icon a program or shortcut carries in itself.
    Own(PathBuf),
    /// A small picture of what a file holds, for a list.
    Thumbnail(PathBuf),
    /// A larger one of the chosen file, for the preview.
    Picture(PathBuf, bool),
    /// What a video or sound file says about itself.
    Details(PathBuf, bool),
    /// The first lines of a text file.
    Text(PathBuf, bool),
}

pub struct Pixels {
    pub width: usize,
    pub height: usize,
    /// Red, green, blue and alpha, already multiplied by alpha.
    pub rgba: Vec<u8>,
}

enum Got {
    Picture(Option<Pixels>),
    /// There would be a picture if FFmpeg were installed.
    NeedsFfmpeg,
    Details(Option<Box<Details>>),
    Text(Option<String>),
}

enum Held {
    Waiting,
    Picture(Option<egui::TextureHandle>),
    NeedsFfmpeg,
    Details(Option<Box<Details>>),
    Text(Option<String>),
}

/// The newest requests are served first: they are what is on screen now.
type Queue = Arc<(Mutex<Vec<Want>>, Condvar)>;

pub struct Art {
    queue: Queue,
    /// Icons by kind read no drive, so a slow one never holds them up.
    kinds: Queue,
    answers: Receiver<(Want, Got)>,
    held: HashMap<Want, Held>,
}

/// Requests older than this many are dropped; they have scrolled away.
const WAITING: usize = 300;
/// How many answers are kept before starting over.
const KEPT: usize = 800;
const TEXT_BYTES: usize = 6000;
/// The sides of the pictures, in pixels at most.
const SMALL: u32 = 144;
const LARGE: u32 = 640;

impl Art {
    pub fn new(ctx: egui::Context) -> Art {
        let (queue, kinds): (Queue, Queue) = Default::default();
        let (send, answers) = channel();
        for mine in [&queue, &kinds] {
            let (mine, send, ctx) = (mine.clone(), send.clone(), ctx.clone());
            std::thread::spawn(move || work(&mine, &send, &ctx));
        }
        Art { queue, kinds, answers, held: HashMap::new() }
    }

    /// Takes in what has arrived since the last frame.
    pub fn receive(&mut self, ctx: &egui::Context) {
        while let Ok((want, got)) = self.answers.try_recv() {
            let held = match got {
                Got::Text(text) => Held::Text(text),
                Got::Details(details) => Held::Details(details),
                Got::NeedsFfmpeg => Held::NeedsFfmpeg,
                Got::Picture(pixels) => Held::Picture(pixels.map(|p| {
                    let image =
                        egui::ColorImage::from_rgba_premultiplied([p.width, p.height], &p.rgba);
                    ctx.load_texture("art", image, egui::TextureOptions::LINEAR)
                })),
            };
            self.held.insert(want, held);
        }
    }

    /// Lets go of all that came from files, as another file may be at a path now.
    /// An answer that is still on its way is replaced by the one asked for next.
    pub fn forget_files(&mut self) {
        self.held.retain(|want, _| matches!(want, Want::Kind { .. }));
    }

    fn ask(&mut self, want: &Want) {
        if self.held.contains_key(want) {
            return;
        }
        if self.held.len() >= KEPT {
            self.held.clear();
        }
        self.held.insert(want.clone(), Held::Waiting);
        let queue = match want {
            Want::Kind { .. } => &self.kinds,
            _ => &self.queue,
        };
        let (list, bell) = &**queue;
        let mut list = list.lock().unwrap_or_else(|e| e.into_inner());
        list.push(want.clone());
        if list.len() > WAITING {
            let dropped = list.remove(0);
            self.held.remove(&dropped);
        }
        bell.notify_one();
    }

    /// The picture, if it has come. Asks for it if nobody has.
    pub fn picture(&mut self, want: &Want) -> Option<egui::TextureHandle> {
        self.ask(want);
        match self.held.get(want) {
            Some(Held::Picture(texture)) => texture.clone(),
            _ => None,
        }
    }

    /// Whether the picture that was asked for is missing for want of FFmpeg.
    pub fn needs_ffmpeg(&self, want: &Want) -> bool {
        matches!(self.held.get(want), Some(Held::NeedsFfmpeg))
    }

    pub fn details(&mut self, want: &Want) -> Option<&Details> {
        self.ask(want);
        match self.held.get(want) {
            Some(Held::Details(details)) => details.as_deref(),
            _ => None,
        }
    }

    pub fn text(&mut self, want: &Want) -> Option<String> {
        self.ask(want);
        match self.held.get(want) {
            Some(Held::Text(text)) => text.clone(),
            _ => None,
        }
    }
}

fn work(queue: &Queue, send: &Sender<(Want, Got)>, ctx: &egui::Context) {
    system::start();
    loop {
        let want = {
            let (list, bell) = &**queue;
            let mut list = list.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                match list.pop() {
                    Some(want) => break want,
                    None => list = bell.wait(list).unwrap_or_else(|e| e.into_inner()),
                }
            }
        };
        // The drives as they are now: a share may have taken the place of a
        // folder or a drive letter since it was scanned.
        let got = fetch(&want, || Volumes::current().ok());
        if send.send((want, got)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

/// Nothing is fetched from a network drive unless it was asked for. Without a
/// list of the drives, any of them might be one.
fn fetch(want: &Want, volumes: impl Fn() -> Option<Volumes>) -> Got {
    let near = |path: &Path| volumes().is_some_and(|v| !v.leads_to_network(path));
    match want {
        Want::Kind { extension, folder } => Got::Picture(system::kind(extension, *folder)),
        Want::Own(path) => Got::Picture(near(path).then(|| system::own(path)).flatten()),
        Want::Thumbnail(path) => {
            Got::Picture(near(path).then(|| system::picture(path, SMALL)).flatten())
        }
        Want::Picture(path, asked) => {
            if !*asked && !near(path) {
                return Got::Picture(None);
            }
            // The system first: it is quicker, and knows more than video.
            match system::picture(path, LARGE).map_or_else(|| still(path, LARGE), Ok) {
                Ok(pixels) => Got::Picture(Some(pixels)),
                Err(No::Picture) => Got::Picture(None),
                Err(No::Ffmpeg) => Got::NeedsFfmpeg,
            }
        }
        Want::Details(path, asked) => {
            let may = *asked || near(path);
            Got::Details(may.then(|| of_file(path).ok().flatten()).flatten().map(Box::new))
        }
        Want::Text(path, asked) => {
            let may = *asked || near(path);
            Got::Text(may.then(|| beginning(path)).flatten())
        }
    }
}

/// Whether reading a file would first download it.
pub(crate) fn online_only(path: &Path) -> bool {
    system::online_only(path)
}

/// The first part of a file, if it reads as text.
fn beginning(path: &Path) -> Option<String> {
    use std::io::Read;
    if system::online_only(path) || !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(TEXT_BYTES as u64).read_to_end(&mut bytes).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether a Mac's file flags say the contents are not on this disk, as iCloud
/// leaves them to save space (`SF_DATALESS`).
#[cfg(any(test, target_os = "macos"))]
fn dataless(flags: u32) -> bool {
    flags & 0x4000_0000 != 0
}

#[cfg(windows)]
mod system {
    use super::Pixels;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use std::path::Path;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
        GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
    };
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_SYSICONINDEX,
        SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHGetImageList, SHIL_EXTRALARGE, SIIGBF_ICONONLY,
        SIIGBF_THUMBNAILONLY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
    use windows::core::PCWSTR;

    pub fn start() {
        // SAFETY: called once, first, on a thread that only does this work.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    /// Reading such a file would download it.
    pub fn online_only(path: &Path) -> bool {
        const OFFLINE: u32 = 0x1000;
        const RECALL: u32 = 0x0004_0000 | 0x0040_0000;
        std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & (OFFLINE | RECALL) != 0)
    }

    pub fn kind(extension: &str, folder: bool) -> Option<Pixels> {
        let name = if folder { "folder".into() } else { format!("file.{extension}") };
        let name = wide(Path::new(&name));
        let attributes = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        let mut info = SHFILEINFOW::default();
        // SAFETY: the name ends in zero and `info` is the size that is given.
        unsafe {
            let found = SHGetFileInfoW(
                PCWSTR(name.as_ptr()),
                attributes,
                Some(&mut info),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
            );
            if found == 0 {
                return None;
            }
            let list: IImageList = SHGetImageList(SHIL_EXTRALARGE as i32).ok()?;
            let icon = list.GetIcon(info.iIcon, ILD_TRANSPARENT.0).ok()?;
            let pixels = from_icon(icon);
            let _ = DestroyIcon(icon);
            pixels
        }
    }

    pub fn own(path: &Path) -> Option<Pixels> {
        if online_only(path) {
            return None;
        }
        image(path, 48, false)
    }

    pub fn picture(path: &Path, side: u32) -> Option<Pixels> {
        if online_only(path) {
            return None;
        }
        image(path, side, true)
    }

    fn image(path: &Path, side: u32, thumbnail: bool) -> Option<Pixels> {
        let name = wide(path);
        let flags = if thumbnail { SIIGBF_THUMBNAILONLY } else { SIIGBF_ICONONLY };
        // SAFETY: the name ends in zero, and the bitmap is freed once copied.
        unsafe {
            let item: IShellItemImageFactory =
                SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
            let side = side as i32;
            let bitmap = item.GetImage(SIZE { cx: side, cy: side }, flags).ok()?;
            let pixels = from_bitmap(bitmap);
            let _ = DeleteObject(bitmap.into());
            pixels
        }
    }

    unsafe fn from_icon(icon: HICON) -> Option<Pixels> {
        let mut info = ICONINFO::default();
        // SAFETY: the two bitmaps this hands out are freed below.
        unsafe {
            GetIconInfo(icon, &mut info).ok()?;
            // Icons come with their edges not yet multiplied by how solid they are.
            let pixels = from_bitmap(info.hbmColor).map(|mut pixels| {
                for p in pixels.rgba.as_chunks_mut::<4>().0 {
                    let alpha = u16::from(p[3]);
                    for c in &mut p[..3] {
                        *c = (u16::from(*c) * alpha / 255) as u8;
                    }
                }
                pixels
            });
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
            pixels
        }
    }

    unsafe fn from_bitmap(bitmap: HBITMAP) -> Option<Pixels> {
        let mut about = BITMAP::default();
        // SAFETY: each struct is the size that is given, and the buffer holds
        // every row that is asked for.
        unsafe {
            let read = GetObjectW(
                bitmap.into(),
                size_of::<BITMAP>() as i32,
                Some((&raw mut about).cast::<c_void>()),
            );
            let (width, height) = (about.bmWidth, about.bmHeight.abs());
            if read == 0 || !(1..=2048).contains(&width) || !(1..=2048).contains(&height) {
                return None;
            }
            let mut wanted = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // Negative asks for the top row first.
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut rgba = vec![0u8; (width * height * 4) as usize];
            let screen = GetDC(None);
            let rows = GetDIBits(
                screen,
                bitmap,
                0,
                height as u32,
                Some(rgba.as_mut_ptr().cast()),
                &mut wanted,
                DIB_RGB_COLORS,
            );
            ReleaseDC(None, screen);
            if rows == 0 {
                return None;
            }
            let no_alpha = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
            for p in rgba.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
                if no_alpha {
                    p[3] = 255;
                }
            }
            Some(Pixels { width: width as usize, height: height as usize, rgba })
        }
    }
}

/// A Mac hands out icons through AppKit and pictures through Quick Look, which
/// opens the file in a process of its own.
#[cfg(target_os = "macos")]
mod system {
    use super::Pixels;
    use block2::RcBlock;
    use objc2::AnyThread;
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::{
        NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext, NSImage, NSWorkspace,
    };
    use objc2_foundation::{NSError, NSPoint, NSRect, NSSize, NSString, NSURL};
    use objc2_quick_look_thumbnailing::{
        QLThumbnailGenerationRequest, QLThumbnailGenerationRequestRepresentationTypes,
        QLThumbnailGenerator, QLThumbnailRepresentation,
    };
    use std::path::Path;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// Pixels on each side: sharp at the largest size shown on a Retina screen.
    const SIDE: usize = 96;

    pub fn start() {}

    /// Reading such a file would download it.
    pub fn online_only(path: &Path) -> bool {
        use std::os::macos::fs::MetadataExt;
        std::fs::metadata(path).is_ok_and(|m| super::dataless(m.st_flags()))
    }

    pub fn picture(path: &Path, side: u32) -> Option<Pixels> {
        if !std::fs::metadata(path).ok()?.is_file() || online_only(path) {
            return None;
        }
        let path = path.to_str()?;
        autoreleasepool(|_| {
            let (send, answer) = channel();
            let done =
                RcBlock::new(move |found: *mut QLThumbnailRepresentation, _: *mut NSError| {
                    // SAFETY: Quick Look hands over nothing, or a picture that
                    // lives until this returns.
                    let found = unsafe { found.as_ref() };
                    let image = found.map(|found| unsafe { found.NSImage() });
                    let _ = send.send(image.and_then(|image| {
                        let size = image.size();
                        let most = size.width.max(size.height);
                        // Neither nothing nor "not a number" can be drawn.
                        if most.is_nan() || most < 1.0 {
                            return None;
                        }
                        let scale = f64::from(side) / most;
                        let across = |side: f64| ((side * scale).round() as usize).max(1);
                        drawn(&image, across(size.width), across(size.height))
                    }));
                });
            // SAFETY: plain calls, with a block that may run on any thread: all
            // it holds is one end of a channel.
            unsafe {
                let request =
                    QLThumbnailGenerationRequest::initWithFileAtURL_size_scale_representationTypes(
                        QLThumbnailGenerationRequest::alloc(),
                        &NSURL::fileURLWithPath(&NSString::from_str(path)),
                        NSSize::new(side.into(), side.into()),
                        1.0,
                        // The content itself, and never the icon of its kind.
                        QLThumbnailGenerationRequestRepresentationTypes::Thumbnail,
                    );
                let generator = QLThumbnailGenerator::sharedGenerator();
                generator.generateBestRepresentationForRequest_completionHandler(&request, &done);
                let pixels = answer.recv_timeout(Duration::from_secs(15));
                if pixels.is_err() {
                    generator.cancelRequest(&request);
                }
                pixels.ok().flatten()
            }
        })
    }

    pub fn kind(extension: &str, folder: bool) -> Option<Pixels> {
        // Takes an extension or a type name; these two are type names.
        let kind = match (folder, extension) {
            (true, _) => "public.folder",
            (false, "") => "public.data",
            (false, extension) => extension,
        };
        autoreleasepool(|_| {
            // Deprecated for `iconForContentType`, which wants one more library.
            #[allow(deprecated)]
            let icon = NSWorkspace::sharedWorkspace().iconForFileType(&NSString::from_str(kind));
            drawn(&icon, SIDE, SIDE)
        })
    }

    /// The icon of an app or a file, which reads that item.
    pub fn own(path: &Path) -> Option<Pixels> {
        std::fs::symlink_metadata(path).ok()?;
        if online_only(path) {
            return None;
        }
        let path = path.to_str()?;
        autoreleasepool(|_| {
            let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
            drawn(&icon, SIDE, SIDE)
        })
    }

    /// Draws an icon or a picture into pixels of our own.
    fn drawn(image: &NSImage, width: usize, height: usize) -> Option<Pixels> {
        // SAFETY: with no planes given, the picture makes and owns its buffer,
        // which is read only while it lives and only as far as its rows go.
        unsafe {
            let bitmap = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                width as isize,
                height as isize,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                width as isize * 4,
                32,
            )?;
            let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
            NSGraphicsContext::saveGraphicsState_class();
            NSGraphicsContext::setCurrentContext(Some(&context));
            let whole = NSSize::new(width as f64, height as f64);
            image.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), whole));
            NSGraphicsContext::restoreGraphicsState_class();
            let data = bitmap.bitmapData();
            if data.is_null() || bitmap.bytesPerRow() != width as isize * 4 {
                return None;
            }
            let rgba = std::slice::from_raw_parts(data, width * height * 4).to_vec();
            Some(Pixels { width, height, rgba })
        }
    }
}

/// Elsewhere the window draws its own simple icons, and has pictures of videos
/// where FFmpeg is installed.
#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use super::Pixels;
    use std::path::Path;

    pub fn start() {}
    pub fn online_only(_: &Path) -> bool {
        false
    }
    pub fn kind(_: &str, _: bool) -> Option<Pixels> {
        None
    }
    pub fn own(_: &Path) -> Option<Pixels> {
        None
    }
    pub fn picture(_: &Path, _: u32) -> Option<Pixels> {
        None
    }
}

/// Only a Mac can answer these, so GitHub's Macs are where they run.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::system;

    /// Something was drawn, in the shape the window expects.
    fn drawn(pixels: Option<super::Pixels>) {
        let pixels = pixels.expect("an icon");
        assert_eq!(pixels.rgba.len(), pixels.width * pixels.height * 4);
        assert!(pixels.rgba.chunks(4).any(|p| p[3] > 0), "the icon is empty");
    }

    #[test]
    fn a_file_on_this_disk_is_not_taken_for_an_online_one() {
        let file = tempfile::NamedTempFile::new().expect("a file");
        assert!(!system::online_only(file.path()));
    }

    /// Quick Look needs a session with a screen, so its picture may stay out. It
    /// may not hang, and what does come has the shape of the video.
    #[test]
    fn quick_look_draws_a_video_or_says_no() {
        let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/h264.mp4");
        // Written past the test's own capture, so that a run says which it was.
        use std::io::Write;
        let mut say = std::io::stderr();
        match system::picture(std::path::Path::new(sample), 144) {
            Some(pixels) => {
                let _ = writeln!(say, "Quick Look drew {} x {}", pixels.width, pixels.height);
                assert!(pixels.width <= 144 && pixels.height <= 144);
                drawn(Some(pixels));
            }
            None => {
                let _ = writeln!(say, "Quick Look drew nothing here");
            }
        }
        assert!(system::picture(std::path::Path::new("/nowhere/a.mov"), 144).is_none());
    }

    #[test]
    fn the_system_hands_out_icons_for_files_folders_and_apps() {
        system::start();
        drawn(system::kind("mov", false));
        drawn(system::kind("no-such-kind", false));
        drawn(system::kind("", false));
        drawn(system::kind("", true));
        drawn(system::own(std::path::Path::new("/System/Applications/Calculator.app")));
    }
}

#[cfg(test)]
mod dataless_tests {
    #[test]
    fn a_mac_file_without_its_contents_is_known_by_its_flag() {
        assert!(super::dataless(0x4000_0000));
        assert!(super::dataless(0x4000_0020));
        assert!(!super::dataless(0));
        assert!(!super::dataless(0x20));
    }
}

#[cfg(test)]
mod share_tests {
    #[test]
    fn a_file_on_a_share_is_read_only_when_it_was_asked_for() {
        use super::{Got, Want, fetch};
        use drabscan::volumes::{Drive, Kind, Volumes};
        let keep = tempfile::tempdir().unwrap();
        let file = keep.path().join("a.txt");
        std::fs::write(&file, "made up").unwrap();
        let movie = keep.path().join("a.mov");
        let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/camera.mov");
        std::fs::copy(sample, &movie).unwrap();
        let read = |kind: Option<Kind>, asked| {
            let drive = |kind| Drive { path: keep.path().into(), kind, source: String::new() };
            let volumes = || kind.map(|kind| Volumes { drives: vec![drive(kind)] });
            let text = match fetch(&Want::Text(file.clone(), asked), volumes) {
                Got::Text(text) => text.is_some(),
                _ => unreachable!(),
            };
            match fetch(&Want::Details(movie.clone(), asked), volumes) {
                Got::Details(details) => assert_eq!(details.is_some(), text),
                _ => unreachable!(),
            }
            // Not even FFmpeg is looked for when the file may not be read.
            if !text {
                let picture = fetch(&Want::Picture(movie.clone(), asked), volumes);
                assert!(matches!(picture, Got::Picture(None)));
                let small = fetch(&Want::Thumbnail(movie.clone()), volumes);
                assert!(matches!(small, Got::Picture(None)));
            }
            text
        };
        assert!(read(Some(Kind::Local), false));
        // As when a share is mounted over a folder that was scanned before.
        assert!(!read(Some(Kind::Network), false));
        assert!(read(Some(Kind::Network), true));
        assert!(!read(None, false), "nobody knows which drives there are");
    }
}
