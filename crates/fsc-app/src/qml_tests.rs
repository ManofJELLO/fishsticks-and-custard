//! The popup's and the tray's QML, tested by itself: `qml-tests/tst_*.qml`,
//! run by Qt's own qmltestrunner against the real `qml/` files, with
//! stand-ins for the types that are Rust's (`Backend`, `Raster`).
//!
//! Only with `FSC_QML_TESTS=1` (as CI has it), since it needs qmltestrunner
//! and Qt's QtTest module: `FSC_QML_TESTS=1 cargo test -p fsc-app qml`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn runner() -> PathBuf {
    let qmake = std::env::var("QMAKE").ok().into_iter().chain(["qmake6".into(), "qmake".into()]);
    for q in qmake {
        let Ok(out) = Command::new(&q).args(["-query", "QT_INSTALL_BINS"]).output() else { continue };
        let at = Path::new(String::from_utf8_lossy(&out.stdout).trim()).join("qmltestrunner");
        if at.is_file() {
            return at;
        }
    }
    PathBuf::from("qmltestrunner")
}

#[test]
fn qml_behaves() {
    if std::env::var_os("FSC_QML_TESTS").is_none() {
        eprintln!("skipped: set FSC_QML_TESTS=1 to run the QML tests");
        return;
    }
    // The module as the build makes it, from the same files.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = std::env::temp_dir().join(format!("fsc-qml-tests-{}", std::process::id()));
    let module = dir.join("dev/fsc/app");
    std::fs::create_dir_all(&module).unwrap();
    let mut qmldir = String::from("module dev.fsc.app\n");
    let mut take = |from: &Path| {
        let name = from.file_stem().unwrap().to_str().unwrap().to_string();
        let singleton = if std::fs::read_to_string(from).unwrap().starts_with("pragma Singleton") { "singleton " } else { "" };
        qmldir += &format!("{singleton}{name} 1.0 {name}.qml\n");
        std::fs::copy(from, module.join(format!("{name}.qml"))).unwrap();
    };
    for entry in std::fs::read_dir(root.join("qml")).unwrap() {
        take(&entry.unwrap().path());
    }
    let tests = root.join("qml-tests");
    take(&tests.join("Backend.qml"));
    take(&tests.join("Raster.qml"));
    std::fs::write(module.join("qmldir"), qmldir).unwrap();

    let mut failed = Vec::new();
    for test in ["tst_popup.qml", "tst_settings.qml", "tst_tray.qml"] {
        let out = Command::new(runner())
            .arg("-import")
            .arg(&dir)
            .arg("-input")
            .arg(tests.join(test))
            .env("QT_QPA_PLATFORM", "offscreen")
            .env("QT_QUICK_BACKEND", "software")
            .env("QT_FORCE_STDERR_LOGGING", "1")
            .output()
            .expect("qmltestrunner (Qt's declarative development tools) to run");
        if !out.status.success() {
            failed.push(format!("{test}:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
