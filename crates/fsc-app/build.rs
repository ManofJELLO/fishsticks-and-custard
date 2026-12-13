use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

fn main() {
    // fsc_qt.h asks the compositor for its protocols (has_layer_shell).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-lib=wayland-client");
    }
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
            "qml/LayerPopup.qml",
            "qml/Line.qml",
            "qml/Past.qml",
            "qml/PillButton.qml",
            "qml/Popup.qml",
            "qml/Raised.qml",
            "qml/Shot.qml",
            "qml/SpeakerButton.qml",
            "qml/TrayIcon.qml",
            "qml/WindowPopup.qml",
        ]);
    CxxQtBuilder::new_qml_module(module)
        .qt_module("Quick")
        .qt_module("QuickControls2")
        .files(["src/qt/bridge.rs"])
        // HyprCustard's shader for its styles' soft shapes (qml/Raised.qml),
        // compiled by packaging/release/shaders.sh, so building needs no qsb.
        .qrc_resources(["shaders/neu.frag.qsb"])
        .build();
}
