import QtQuick 2.12
import Lomiri.Components 1.3

MainView {
    id: root
    applicationName: "lomiri-tweak-tool"
    width: units.gu(50)
    height: units.gu(80)

    PageStack {
        id: stack
        Component.onCompleted: push(Qt.resolvedUrl("pages/Home.qml"))
    }
}
