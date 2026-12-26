// Put in a Flickable that isn't `interactive`: scrolls it by the wheel, a
// touchpad or a finger, and not by dragging the mouse, which would take the
// press from a control. (Flickable's own `acceptedButtons` needs Qt 6.9.)
import QtQuick

Item {
    id: by

    required property Flickable view

    width: by.view.width
    height: Math.max(by.view.height, by.view.contentHeight)

    function to(y) { by.view.contentY = Math.max(0, Math.min(by.view.contentHeight - by.view.height, y)) }

    WheelHandler {
        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
        // A notch is 120; it's worth two lines or so.
        onWheel: (e) => by.to(by.view.contentY - (e.pixelDelta.y || e.angleDelta.y / 2))
    }
    DragHandler {
        property real from: 0
        target: null
        acceptedDevices: PointerDevice.TouchScreen
        xAxis.enabled: false
        grabPermissions: PointerHandler.CanTakeOverFromAnything
        onActiveChanged: if (active) from = by.view.contentY + activeTranslation.y
        onActiveTranslationChanged: if (active) by.to(from - activeTranslation.y)
    }
}
