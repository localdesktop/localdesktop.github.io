import QtQuick 2.12
import Lomiri.Components 1.3
import Lomiri.Components.ListItems 1.3 as ListItems

Page {
    header: PageHeader { id: header; title: i18n.tr("Session") }

    Column {
        anchors { top: header.bottom; left: parent.left; right: parent.right }
        ListItem {
            height: hint.height + units.gu(2)
            Label {
                id: hint
                anchors { left: parent.left; right: parent.right; margins: units.gu(2); verticalCenter: parent.verticalCenter }
                wrapMode: Text.WordWrap
                text: i18n.tr("These apply the next time AndroLomiri starts.")
            }
        }
        ListItem {
            ListItemLayout {
                title.text: i18n.tr("Sound")
                Switch { SlotsLayout.position: SlotsLayout.Trailing; checked: backend.session("sound"); onClicked: backend.setSession("sound", checked) }
            }
        }
        ListItem {
            ListItemLayout {
                title.text: i18n.tr("GPU acceleration")
                subtitle.text: i18n.tr("Qualcomm GPUs only; others always use software rendering.")
                Switch { SlotsLayout.position: SlotsLayout.Trailing; checked: backend.session("gpu"); onClicked: backend.setSession("gpu", checked) }
            }
        }
        ListItems.ItemSelector {
            text: i18n.tr("Device mode")
            model: backend.modes
            selectedIndex: Math.max(0, backend.modes.indexOf(backend.session("mode")))
            onSelectedIndexChanged: backend.setSession("mode", backend.modes[selectedIndex])
        }
    }
}
