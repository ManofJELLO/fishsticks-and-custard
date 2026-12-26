// Makes the settings window when it's asked for, and lets it go once it's
// closed: most of the time it's in nobody's way, nor in memory.
import QtQml
import dev.fsc.app

QtObject {
    id: maker

    property SettingsWindow window: null
    property Component part: Component { SettingsWindow {} }

    property Connections asked: Connections {
        target: Backend
        function onShowSettings() {
            if (!maker.window) {
                maker.window = maker.part.createObject(null)
                if (!maker.window) {
                    console.warn("the settings window couldn't be made:", maker.part.errorString())
                    Backend.settingsClosed()
                    return
                }
                maker.window.gone.connect(maker.letGo)
            }
            maker.window.present()
        }
    }

    function letGo() {
        const window = maker.window
        maker.window = null
        window.destroy()
        Backend.settingsClosed()
    }
}
