import QtQuick

// A stand-in for the Rust `Raster` (src/qt/bridge.rs): draws nothing.
Item {
    property string part
    function update() {}
}
