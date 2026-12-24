//! The Apps view and batch uninstall, on made-up apps only.

use drabscan::index::Store;
use drabscan_window::app::{App, View};
use drabscan_window::apps::{Apps, How, InstalledApp};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Apps that exist only here. "Stubborn" stays after its uninstaller ends.
#[derive(Default)]
struct Pretend {
    gone: Mutex<Vec<String>>,
    ran: Mutex<Vec<String>>,
}

fn pretend(name: &str) -> InstalledApp {
    InstalledApp {
        key: name.into(),
        name: name.into(),
        version: "1.0".into(),
        publisher: "Example Co".into(),
        size: Some(1_000_000),
        installed: "2026-01-02".into(),
        how: How::Command("made-up".into()),
        icon: String::new(),
    }
}

impl Apps for Pretend {
    fn list(&self) -> (Vec<InstalledApp>, Vec<String>) {
        let gone = self.gone.lock().unwrap();
        let names = ["Paint Demo", "Stubborn", "Broken", "Keeper"];
        let apps = names.iter().filter(|n| !gone.iter().any(|g| g == *n));
        (apps.map(|n| pretend(n)).collect(), Vec::new())
    }

    fn uninstall(&self, app: &InstalledApp) -> Result<(), String> {
        self.ran.lock().unwrap().push(app.name.clone());
        match app.name.as_str() {
            "Broken" => Err("its uninstaller is missing".into()),
            "Stubborn" => Ok(()),
            name => {
                self.gone.lock().unwrap().push(name.into());
                Ok(())
            }
        }
    }

    fn present(&self, app: &InstalledApp) -> bool {
        !self.gone.lock().unwrap().contains(&app.name)
    }
}

fn steps(window: &mut Harness<'static, App>, until: impl Fn(&Harness<'static, App>) -> bool) {
    let start = Instant::now();
    loop {
        window.step();
        if until(window) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
        std::thread::sleep(Duration::from_millis(5));
    }
    window.run_steps(3);
}

fn click(window: &mut Harness<'static, App>, label: &str) {
    window.get_by_label(label).click();
    window.run_steps(3);
}

#[test]
fn ticked_apps_are_uninstalled_only_after_a_yes_and_each_result_is_said() {
    let keep = tempfile::tempdir().unwrap();
    let data = keep.path().join("data");
    let apps = Arc::new(Pretend::default());
    let (store, given) = (Store { folder: data.clone() }, apps.clone());
    let mut window = Harness::builder()
        .with_size([1280.0, 800.0])
        .build_eframe(move |cc| App::with_apps(cc.egui_ctx.clone(), store, given));
    window.state_mut().set_view(View::Apps);
    steps(&mut window, |w| !w.state().busy());

    click(&mut window, "Paint Demo");
    click(&mut window, "Stubborn");
    click(&mut window, "Broken");
    click(&mut window, "Uninstall 3 apps…");
    window.get_by_label("• Paint Demo  1.0  ·  Example Co");
    assert_eq!(window.query_all_by_label("Runs: made-up").count(), 3);
    click(&mut window, "Cancel");
    assert!(apps.ran.lock().unwrap().is_empty(), "nothing runs without a yes");

    click(&mut window, "Uninstall 3 apps…");
    click(&mut window, "Yes, uninstall these 3");
    // The batch waits at the one that is still listed, until told to go on.
    let waiting =
        |w: &Harness<'static, App>| w.query_by_label_contains("Stubborn is still listed").is_some();
    steps(&mut window, waiting);
    click(&mut window, "Skip it");
    steps(&mut window, |w| !w.state().busy());

    assert_eq!(*apps.ran.lock().unwrap(), ["Broken", "Paint Demo", "Stubborn"]);
    window.get_by_label_contains("Paint Demo: uninstalled");
    window.get_by_label_contains("Stubborn: still installed");
    window.get_by_label_contains("Broken: not uninstalled, its uninstaller is missing");
    assert!(window.query_by_label("Paint Demo").is_none(), "the list is read again");
    window.get_by_label("Keeper");
    let log = std::fs::read_to_string(data.join("uninstall.log")).unwrap();
    assert!(log.contains("Paint Demo: uninstalled") && !log.contains("Keeper"), "{log}");

    // The history is still there after the results are dismissed.
    click(&mut window, "Dismiss");
    click(&mut window, "History (3)");
    window.get_by_label("Paint Demo");
    window.get_by_label("still installed");
    window.get_by_label("uninstalled");
}

/// The real Windows reader and runner, pointed at made-up registry entries.
#[cfg(windows)]
#[test]
fn windows_entries_are_read_and_their_own_uninstaller_is_run() {
    use drabscan_window::apps::System;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let root = format!(r"Software\drabscan-test-{}", std::process::id());
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let add = |key: &str, values: &[(&str, &str)]| {
        let (entry, _) = user.create_subkey(format!(r"{root}\{key}")).unwrap();
        for (name, value) in values {
            entry.set_value(name, value).unwrap();
        }
        entry
    };
    let remove = format!(r#""C:\Windows\System32\reg.exe" delete "HKCU\{root}\paint" /f"#);
    add("paint", &[("DisplayName", "Paint Demo"), ("UninstallString", &remove)]);
    add("part", &[("DisplayName", "Hidden Part")]).set_value("SystemComponent", &1u32).unwrap();

    let system = System::under(&root);
    let (apps, _) = system.list();
    let names: Vec<_> = apps.iter().map(|a| a.name.as_str()).collect();
    let result = apps.first().map(|app| (system.uninstall(app), system.present(app)));
    user.delete_subkey_all(&root).unwrap();
    assert_eq!(names, ["Paint Demo"]);
    assert_eq!(result, Some((Ok(()), false)));
}

/// An app that is no longer listed under the name it had is not called
/// uninstalled, and one whose launcher never ends does not hold up the batch.
#[test]
fn what_happened_is_said_truthfully() {
    use drabscan_window::apps::{Control, Outcome, Step, batch};

    struct Odd {
        launched: Mutex<bool>,
    }
    impl Apps for Odd {
        fn list(&self) -> (Vec<InstalledApp>, Vec<String>) {
            (Vec::new(), Vec::new())
        }
        fn uninstall(&self, _: &InstalledApp) -> Result<(), String> {
            *self.launched.lock().unwrap() = true;
            std::thread::sleep(Duration::from_secs(60));
            Ok(())
        }
        fn present(&self, app: &InstalledApp) -> bool {
            app.name == "Launcher" && !*self.launched.lock().unwrap()
        }
    }

    let apps: Arc<dyn Apps> = Arc::new(Odd { launched: Mutex::new(false) });
    let mut ended = Vec::new();
    let start = Instant::now();
    let chosen = [pretend("Moved"), pretend("Launcher")];
    batch(&apps, &chosen, &Control::default(), |step| {
        if let Step::Ended(app, outcome) = step {
            ended.push((app.name.clone(), outcome));
        }
    });
    let expected = [("Moved".into(), Outcome::Gone), ("Launcher".into(), Outcome::Removed)];
    assert_eq!(ended, expected);
    assert!(start.elapsed() < Duration::from_secs(20));
}

/// A registry entry can be rewritten between listing it and saying yes. What
/// was listed is what was agreed to, so nothing else may run.
/// `reg` is found in Windows' own folder, and not wherever drabscan was started.
#[cfg(windows)]
#[test]
fn an_uninstaller_named_without_its_folder_is_windows_own() {
    use drabscan_window::apps::System;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let root = format!(r"Software\drabscan-test-bare-{}", std::process::id());
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let (entry, _) = user.create_subkey(format!(r"{root}\paint")).unwrap();
    entry.set_value("DisplayName", &"Paint Demo").unwrap();
    let remove = format!(r#"reg delete "HKCU\{root}\paint" /f"#);
    entry.set_value("UninstallString", &remove).unwrap();
    let system = System::under(&root);
    let (apps, _) = system.list();
    let result = apps.first().map(|app| (system.uninstall(app), system.present(app)));
    user.delete_subkey_all(&root).unwrap();
    assert_eq!(result, Some((Ok(()), false)));
}

#[cfg(windows)]
#[test]
fn an_uninstaller_that_does_not_say_where_it_is_is_not_looked_for() {
    use drabscan_window::apps::System;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let root = format!(r"Software\drabscan-test-lost-{}", std::process::id());
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let (entry, _) = user.create_subkey(format!(r"{root}\paint")).unwrap();
    entry.set_value("DisplayName", &"Paint Demo").unwrap();
    entry.set_value("UninstallString", &"made-up-remover.exe /S").unwrap();
    let system = System::under(&root);
    let (apps, _) = system.list();
    let result = apps.first().map(|app| system.uninstall(app));
    user.delete_subkey_all(&root).unwrap();
    let said = result.unwrap().unwrap_err();
    assert!(said.contains("does not say where made-up-remover.exe is"), "{said}");
}

#[cfg(windows)]
#[test]
fn an_entry_that_changed_since_it_was_listed_is_not_run() {
    use drabscan_window::apps::{Control, Outcome, Step, System, batch};
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let root = format!(r"Software\drabscan-test-changed-{}", std::process::id());
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let set = |key: &str, name: &str, command: &str| {
        let (entry, _) = user.create_subkey(format!(r"{root}\{key}")).unwrap();
        entry.set_value("DisplayName", &name).unwrap();
        entry.set_value("UninstallString", &command).unwrap();
    };
    // Each command would remove its own marker, so a run can be seen.
    let remove = |marker: &str| {
        user.create_subkey(format!(r"{root}\{marker}")).unwrap();
        format!(r#""C:\Windows\System32\reg.exe" delete "HKCU\{root}\{marker}" /f"#)
    };
    let (first, second) = (remove("ran-first"), remove("ran-second"));
    set("renamed", "Paint Demo", &first);
    set("rewired", "Sound Demo", &first);

    let system = System::under(&root);
    let (mut chosen, _) = system.list();
    chosen.sort_by(|a, b| a.name.cmp(&b.name));
    set("renamed", "Other Demo", &first);
    set("rewired", "Sound Demo", &second);

    let apps: Arc<dyn Apps> = Arc::new(System::under(&root));
    let mut ended = Vec::new();
    let control = Control::default();
    batch(&apps, &chosen, &control, |step| match step {
        // A command that wrongly ran leaves its entry listed; do not wait on it.
        Step::Waiting(_) => control.skip.store(true, std::sync::atomic::Ordering::Relaxed),
        Step::Ended(app, outcome) => ended.push((app.name.clone(), outcome)),
        Step::Started(..) => {}
    });
    let direct: Vec<_> = chosen.iter().map(|app| system.uninstall(app).is_err()).collect();
    let untouched = ["ran-first", "ran-second"]
        .map(|marker| user.open_subkey(format!(r"{root}\{marker}")).is_ok());
    user.delete_subkey_all(&root).unwrap();

    let gone = |name: &str| (name.to_string(), Outcome::Gone);
    assert_eq!(ended, [gone("Paint Demo"), gone("Sound Demo")]);
    assert_eq!(direct, [true, true], "the runner itself refuses too");
    assert_eq!(untouched, [true, true], "neither command ran");
}

/// Only a whole product code is ever handed to Windows Installer.
#[cfg(windows)]
#[test]
fn only_a_well_formed_product_code_is_treated_as_windows_installer() {
    use drabscan_window::apps::System;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let root = format!(r"Software\drabscan-test-msi-{}", std::process::id());
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let good = "{01234567-89AB-CDEF-0123-456789ABCDEF}";
    let keys = [
        ("Good", good),
        ("Extra", "{01234567-89AB-CDEF-0123-456789ABCDEF} /qn extra"),
        ("Words", "{MADE-UP} /qn extra"),
        ("Short", "{01234567-89AB-CDEF-0123-456789ABCDE}"),
        ("Letters", "{0123456Z-89AB-CDEF-0123-456789ABCDEF}"),
    ];
    for (name, key) in keys {
        let (entry, _) = user.create_subkey(format!(r"{root}\{key}")).unwrap();
        entry.set_value("DisplayName", &name).unwrap();
        entry.set_value("WindowsInstaller", &1u32).unwrap();
    }
    let (apps, _) = System::under(&root).list();
    user.delete_subkey_all(&root).unwrap();

    let mut how: Vec<_> = apps.into_iter().map(|a| (a.name, a.how)).collect();
    how.sort_by(|a, b| a.0.cmp(&b.0));
    let none = |name: &str| (name.to_string(), How::None);
    let expected = [
        none("Extra"),
        ("Good".to_string(), How::Msi(good.into())),
        none("Letters"),
        none("Short"),
        none("Words"),
    ];
    assert_eq!(how, expected);
}

#[test]
fn an_unquoted_command_runs_the_longest_program_that_is_really_there() {
    use drabscan_window::apps::split_with;
    let command = r"C:\x\Foo.exe old\un.exe /S";
    let whole = r"C:\x\Foo.exe old\un.exe";
    let both = |p: &str| p == whole || p == r"C:\x\Foo.exe";
    assert_eq!(split_with(command, &both), (whole.into(), "/S".into()));
    let short = |p: &str| p == r"C:\x\Foo.exe";
    assert_eq!(split_with(command, &short), (r"C:\x\Foo.exe".into(), r"old\un.exe /S".into()));
    // With none of them on disk, the first ending is taken, as before.
    assert_eq!(split_with(command, &|_| false), (r"C:\x\Foo.exe".into(), r"old\un.exe /S".into()));
}

/// The same, against real files. They are empty and nothing is run.
#[cfg(windows)]
#[test]
fn the_files_on_disk_decide_where_a_program_name_ends() {
    use drabscan_window::apps::split;
    let keep = tempfile::tempdir().unwrap();
    let at = keep.path().to_str().unwrap();
    std::fs::write(keep.path().join("Foo.exe"), "").unwrap();
    std::fs::create_dir(keep.path().join("Foo.exe old")).unwrap();
    let whole = format!(r"{at}\Foo.exe old\un.exe");
    std::fs::write(&whole, "").unwrap();
    assert_eq!(split(&format!("{whole} /S")), (whole.clone(), "/S".into()));
}

#[test]
fn doubled_quotes_are_understood_and_an_empty_program_is_refused() {
    use drabscan_window::apps::{program_of, split};
    let expected = |p: &str, r: &str| (p.to_string(), r.to_string());
    assert_eq!(split(r#"""C:\x\un.exe"" /S"#), expected(r"C:\x\un.exe", "/S"));
    assert_eq!(split(r#"""C:\A b\un.exe"""#), expected(r"C:\A b\un.exe", ""));
    assert_eq!(split(r#""C:\a.exe" "two words""#), expected(r"C:\a.exe", r#""two words""#));
    for empty in [r#""""#, r#""" /S"#, r#"" " /S"#, r#"""#, "  "] {
        let why = program_of(empty).unwrap_err();
        assert!(why.contains("names no program"), "{empty:?}: {why}");
    }
    assert_eq!(program_of(r#""C:\a.exe" /S"#), Ok(expected(r"C:\a.exe", "/S")));
}

/// Made-up bundles in a temporary folder. The property list is read as text.
mod bundles {
    use super::*;
    use drabscan_window::apps::mac::{self, Bundles};
    use std::path::{Path, PathBuf};

    fn read(plist: &Path) -> Option<String> {
        std::fs::read_to_string(plist).ok()
    }

    fn plist(pairs: &[(&str, &str)]) -> String {
        let pairs: String =
            pairs.iter().map(|(k, v)| format!("<key>{k}</key>\n<string>{v}</string>\n")).collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"x\">\n\
             <plist version=\"1.0\">\n<dict>\n\
             <key>Nested</key><array><dict><key>CFBundleIdentifier</key>\
             <string>com.apple.not.this.one</string></dict></array>\n\
             <key>Empty</key><dict/>\n<key>Yes</key><true/>\n{pairs}</dict>\n</plist>\n"
        )
    }

    fn bundle(folder: &Path, name: &str, id: &str, more: &[(&str, &str)]) -> PathBuf {
        let at = folder.join(name);
        std::fs::create_dir_all(at.join("Contents/MacOS")).unwrap();
        let mut pairs = vec![("CFBundleIdentifier", id)];
        pairs.extend(more);
        std::fs::write(at.join("Contents/Info.plist"), plist(&pairs)).unwrap();
        at
    }

    fn of(folder: &Path, trashed: Arc<Mutex<Vec<PathBuf>>>) -> Bundles {
        Bundles {
            folders: vec![folder.into()],
            read: Box::new(read),
            trash: Box::new(move |path: &Path| {
                trashed.lock().unwrap().push(path.into());
                std::fs::remove_dir_all(path).map_err(|e| e.to_string())
            }),
            own: None,
        }
    }

    #[test]
    fn bundles_are_listed_from_their_property_lists() {
        let keep = tempfile::tempdir().unwrap();
        let apps = keep.path().join("Applications");
        let paint = bundle(
            &apps,
            "Paint.app",
            "org.example.paint",
            &[
                ("CFBundleName", "Paint"),
                ("CFBundleDisplayName", "Paint &amp; Draw &#233;"),
                ("CFBundleShortVersionString", "2.5"),
                ("CFBundleVersion", "812"),
            ],
        );
        std::fs::write(paint.join("Contents/MacOS/paint"), vec![0u8; 5000]).unwrap();
        bundle(
            &apps.join("Utilities"),
            "Tool.app",
            "org.example.tool",
            &[("CFBundleVersion", "7")],
        );
        bundle(&apps.join("Utilities/Deeper"), "Far.app", "org.example.far", &[]);
        bundle(&apps, "Safari.app", "com.apple.Safari", &[]);
        bundle(&apps, "drabscan.app", "org.example.scan", &[]);
        let own = bundle(&apps, "Renamed.app", "org.example.renamed", &[]);
        std::fs::create_dir_all(apps.join("Broken.app/Contents")).unwrap();
        std::fs::write(apps.join("Broken.app/Contents/Info.plist"), "not a list").unwrap();
        std::fs::create_dir_all(apps.join("Hollow.app")).unwrap();

        let missing = keep.path().join("nobody/Applications");
        let exe = own.join("Contents/MacOS/drabscan");
        std::fs::write(&exe, "").unwrap();
        let (mut list, problems) = mac::list(&[apps.clone(), missing], &read, Some(&exe));
        list.sort_by(|a, b| a.name.cmp(&b.name));

        let names: Vec<_> = list.iter().map(|a| (a.name.as_str(), a.version.as_str())).collect();
        assert_eq!(names, [("Paint & Draw é", "2.5"), ("Tool", "7")]);
        assert_eq!(list[0].how, How::Bundle("org.example.paint".into()));
        assert_eq!(list[0].key, paint.to_str().unwrap());
        // The Apps view asks the system for the icon of the bundle itself.
        assert_eq!(list[0].icon, list[0].key);
        let plist = std::fs::metadata(paint.join("Contents/Info.plist")).unwrap().len();
        assert_eq!(list[0].size, Some(5000 + plist));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("Broken.app"), "{problems:?}");
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;
        let keep = tempfile::tempdir().unwrap();
        let (apps, elsewhere) = (keep.path().join("Applications"), keep.path().join("elsewhere"));
        let real = bundle(&elsewhere, "Real.app", "org.example.real", &[]);
        let paint = bundle(&apps, "Paint.app", "org.example.paint", &[]);
        symlink(&real, apps.join("Linked.app")).unwrap();
        symlink(&elsewhere, apps.join("Folder")).unwrap();
        symlink(&real, paint.join("Contents/big")).unwrap();
        let (list, _) = mac::list(&[apps], &read, None);
        assert_eq!(list.len(), 1);
        let plist = std::fs::metadata(paint.join("Contents/Info.plist")).unwrap().len();
        assert_eq!(list[0].size, Some(plist));
    }

    #[test]
    fn only_the_bundle_that_was_listed_goes_to_the_trash() {
        let keep = tempfile::tempdir().unwrap();
        let paint = bundle(keep.path(), "Paint.app", "org.example.paint", &[]);
        let sound = bundle(keep.path(), "Sound.app", "org.example.sound", &[]);
        let trashed = Arc::new(Mutex::new(Vec::new()));
        let system = of(keep.path(), trashed.clone());
        let (mut list, _) = system.list();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        assert!(system.present(&list[0]) && system.unchanged(&list[0]));

        // Another app now sits where Sound was.
        std::fs::remove_dir_all(&sound).unwrap();
        bundle(keep.path(), "Sound.app", "org.example.other", &[]);
        assert!(!system.present(&list[1]) && !system.unchanged(&list[1]));
        assert!(system.uninstall(&list[1]).is_err());
        assert!(trashed.lock().unwrap().is_empty());

        // A list that cannot be read is not proof that the app has gone.
        std::fs::write(paint.join("Contents/Info.plist"), "half written").unwrap();
        assert!(system.present(&list[0]) && !system.unchanged(&list[0]));
        assert!(system.uninstall(&list[0]).is_err());

        bundle(keep.path(), "Paint.app", "org.example.paint", &[]);
        assert_eq!(system.uninstall(&list[0]), Ok(()));
        assert_eq!(*trashed.lock().unwrap(), [paint]);
        assert!(!system.present(&list[0]));
    }

    #[test]
    fn the_path_reaches_the_script_only_as_an_argument() {
        let path = Path::new("/Applications/Odd \"quoted\" $(name).app");
        let args = mac::trash_args(path);
        assert_eq!(args.last().unwrap(), path.as_os_str());
        let script = &args[..args.len() - 1];
        assert!(script.iter().all(|a| !a.to_string_lossy().contains("Odd")));
        assert!(script.iter().any(|a| a.to_string_lossy().contains("item 1 of argv")));
        assert!(mac::trash_error("execution error: Not authorized (-1743)").contains("Automation"));
        assert!(mac::trash_error("execution error: User canceled. (-128)").contains("cancelled"));
    }

    #[test]
    fn the_window_says_that_a_bundle_goes_to_the_trash() {
        let keep = tempfile::tempdir().unwrap();
        let apps = keep.path().join("Applications");
        let paint = bundle(&apps, "Paint.app", "org.example.paint", &[]);
        let system = Arc::new(of(&apps, Arc::new(Mutex::new(Vec::new()))));
        let store = Store { folder: keep.path().join("data") };
        let mut window = Harness::builder()
            .with_size([1280.0, 800.0])
            .build_eframe(move |cc| App::with_apps(cc.egui_ctx.clone(), store, system));
        window.state_mut().set_view(View::Apps);
        steps(&mut window, |w| !w.state().busy());

        click(&mut window, "Paint");
        click(&mut window, "Uninstall 1 app…");
        // The dialog, not the line at the foot, which on a Mac says much the same.
        window.get_by_label_contains("moved to the Trash by Finder");
        window.get_by_label_contains(paint.to_str().unwrap());
        assert!(window.query_by_label_contains("cannot be undone").is_none());
        click(&mut window, "Yes, move 1 to the Trash");
        steps(&mut window, |w| !w.state().busy());
        window.get_by_label_contains("Paint: uninstalled");
        assert!(!paint.exists());
    }
}
