//! Writes the index of an imaginary share, for timing questions at full size:
//!
//!     cargo run --release --example made_up_index -- <data folder> [files]

use drabscan::index::{Builder, NewFile, Store, codec};

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("give a data folder").into();
    let files: usize = args.next().map_or(1_000_000, |n| n.parse().expect("a number of files"));
    let now = drabscan::text::now();
    let mut seed = 1u64;
    let mut random = move |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % below
    };

    let root = if cfg!(windows) { r"\\nas.example\media" } else { "/made-up/media" };
    let mut b = Builder::new(root.into(), now);
    let codecs = ["ProRes 422 HQ", "DNxHR HQ", "H.264", "HEVC (H.265)", "Audio: PCM"]
        .map(|name| b.index().codec_number(name));
    let mut added = 0;
    let mut project = 0;
    while added < files {
        project += 1;
        let top = b.add_dir(0, format!("Project {project:04}").as_bytes());
        let last_touched = random(3000) as i64;
        for folder in ["footage", "audio", "graphics", "exports", "documents"] {
            let parent = b.add_dir(top, folder.as_bytes());
            for day in 0..8 {
                let dir = b.add_dir(parent, format!("day {day}").as_bytes());
                for n in 0..60.min(files - added) {
                    let media = random(3) > 0;
                    let ext = if media { "mov" } else { "txt" };
                    let days = last_touched + random(200) as i64;
                    b.add_file(
                        dir,
                        NewFile {
                            name: format!("P{project:04}_{folder}_{day}_take{n:03}.{ext}")
                                .as_bytes(),
                            size: if media { random(4_000_000_000) } else { random(100_000) },
                            modified: (now - days * 86_400) * 1_000_000_000,
                            codec: if media {
                                codecs[random(5) as usize]
                            } else {
                                codec::NOT_MEDIA
                            },
                        },
                    );
                    added += 1;
                }
            }
        }
    }
    let index = b.finish();
    let store = Store { folder };
    store.save(&index).expect("save the index");
    println!("{} files in {} folders", index.files.len(), index.dirs.len());
}
