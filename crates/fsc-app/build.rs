use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    // fsc_qt.h asks the compositor for its protocols (has_layer_shell).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-lib=wayland-client");
    }
    let module = QmlModule::new("dev.fsc.app").qml_files([
        "qml/Block.qml",
        "qml/LayerPopup.qml",
        "qml/Line.qml",
        "qml/Past.qml",
        "qml/PillButton.qml",
        "qml/Popup.qml",
        "qml/Shot.qml",
        "qml/SpeakerButton.qml",
        "qml/TrayIcon.qml",
        "qml/WindowPopup.qml",
    ]);
    CxxQtBuilder::new_qml_module(module)
        .qt_module("Quick")
        .qt_module("QuickControls2")
        .files(["src/qt/bridge.rs"])
        .build();
}
