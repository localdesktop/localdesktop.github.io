import QtQuick 2.12
import Lomiri.Components 1.3

Page {
    header: PageHeader { id: header; title: i18n.tr("Scaling") }

    // 0 in the config means "derive it from the screen density"; the session then runs at the
    // grid unit the tool was started with.
    property int chosen: backend.session("grid_unit")
    readonly property bool automatic: chosen === 0

    Column {
        anchors { top: header.bottom; left: parent.left; right: parent.right }
        ListItem {
            height: hint.height + units.gu(2)
            divider.visible: false
            Label {
                id: hint
                anchors { left: parent.left; right: parent.right; margins: units.gu(2); verticalCenter: parent.verticalCenter }
                wrapMode: Text.WordWrap
                text: i18n.tr("The grid unit sets how large everything is. Automatic follows the screen density. Changes apply the next time AndroLomiri starts.")
            }
        }
        ListItem {
            ListItemLayout {
                title.text: i18n.tr("Automatic")
                subtitle.text: i18n.tr("Currently %1 px").arg(backend.currentGridUnit)
                Switch {
                    SlotsLayout.position: SlotsLayout.Trailing
                    checked: automatic
                    onClicked: {
                        chosen = checked ? 0 : backend.currentGridUnit
                        backend.setSession("grid_unit", chosen)
                    }
                }
            }
        }
        SliderRow {
            enabled: !automatic
            label: i18n.tr("Grid unit")
            unit: " px"
            minimumValue: 8
            maximumValue: 40
            value: automatic ? backend.currentGridUnit : chosen
            onCommitted: { chosen = value; backend.setSession("grid_unit", value) }
        }
    }
}
