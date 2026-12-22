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
