use std::path::PathBuf;
use std::process::Command;

use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

/// Where Qt keeps QtGui's private headers (Qt's base development package;
/// Debian's is qt6-base-private-dev), for cpp/blur.cpp, which does without
/// where they're missing.
fn private_gui_headers() -> Option<PathBuf> {
    let qmake = std::env::var("QMAKE").ok().into_iter().chain(["qmake6".into(), "qmake".into()]);
    let ask = |qmake: &str, what: &str| {
        let out = Command::new(qmake).args(["-query", what]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    for q in qmake {
        let (Some(version), Some(headers)) = (ask(&q, "QT_VERSION"), ask(&q, "QT_INSTALL_HEADERS")) else { continue };
        let dir = PathBuf::from(headers).join("QtGui").join(&version).join("QtGui");
        if version.starts_with('6') && dir.join("qpa/qplatformnativeinterface.h").is_file() {
            return Some(dir);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-env-changed=QMAKE");
    // fsc_qt.h blurs the popup's window on Windows 11 (float_window).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=dwmapi");
    }
    let module = QmlModule::new("dev.fsc.app")
        // The style's numbers, for every shape (a QML singleton).
        .qml_file(QmlFile::from("qml/Look.qml").singleton(true))
        .qml_files([
            "qml/Block.qml",
            "qml/Caret.qml",
            "qml/Face.qml",
            "qml/LayerMarker.qml",
            "qml/LayerPopup.qml",
            "qml/Line.qml",
            "qml/MarkerPill.qml",
            "qml/Past.qml",
            "qml/PillButton.qml",
            "qml/Popup.qml",
            "qml/Raised.qml",
            "qml/ScrollBy.qml",
            "qml/SettingRow.qml",
            "qml/Settings.qml",
            "qml/SettingsWindow.qml",
            "qml/Shadow.qml",
            "qml/Shot.qml",
            "qml/SpeakerButton.qml",
            "qml/TrayIcon.qml",
            "qml/WindowMarker.qml",
            "qml/WindowPopup.qml",
        ]);
    let mut builder = CxxQtBuilder::new_qml_module(module);
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        match private_gui_headers() {
            Some(dir) => builder = builder.include_dir(dir),
            None => println!(
                "cargo:warning=Qt's private headers aren't installed: the compositor may blur behind the layer popup's shadow too"
            ),
        }
    }
    builder
        .qt_module("Quick")
        .qt_module("QuickControls2")
        .files(["src/qt/bridge.rs"])
        .cpp_file("cpp/blur.cpp")
        // HyprCustard's shader for its styles' soft shapes (qml/Raised.qml),
        // compiled by packaging/release/shaders.sh, so building needs no qsb.
        .qrc_resources(["shaders/neu.frag.qsb"])
        .build();
    // fsc_qt.h asks the compositor for its protocols (has_layer_shell), and
    // cpp/blur.cpp for blur. Said after the build above, so the linker meets
    // these after the code that needs them: GNU ld (Nix on ARM) drops a
    // library it meets first. Qt Quick again for the QML types' registration,
    // which cxx-qt-build's own list names too early for it.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-lib=Qt6Quick");
        println!("cargo:rustc-link-lib=wayland-client");
    }
}
