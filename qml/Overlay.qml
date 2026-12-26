import QtQuick
import QtQuick.Window
import QtWebEngine
import QtWebChannel

// Transparent click-through window hosting the upstream CatCursor page. It is
// a small fixed-size surface that follows the cat; native code owns its
// position, layer-shell role and input region.
Window {
    id: root

    color: "transparent"
    flags: Qt.FramelessWindowHint | Qt.WindowTransparentForInput | Qt.WindowDoesNotAcceptFocus

    property url pageUrl

    WebChannel {
        id: channel
        objectName: "channel"
    }

    WebEngineView {
        id: view
        anchors.fill: parent
        backgroundColor: "transparent"
        webChannel: channel
        url: root.pageUrl
        focus: false
        settings.localContentCanAccessRemoteUrls: false
        settings.javascriptCanOpenWindows: false
        settings.focusOnNavigationEnabled: false
        userScripts.collection: [
            {
                name: "qwebchannel",
                sourceUrl: "qrc:///qtwebchannel/qwebchannel.js",
                injectionPoint: WebEngineScript.DocumentCreation,
                worldId: WebEngineScript.MainWorld
            }
        ]
        onNewWindowRequested: function (request) { request.rejected = true }
    }
}
