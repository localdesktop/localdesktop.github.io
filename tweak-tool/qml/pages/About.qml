import QtQuick 2.12
import Lomiri.Components 1.3

Page {
    header: PageHeader { id: header; title: i18n.tr("About") }
    Column {
        anchors { top: header.bottom; left: parent.left; right: parent.right; margins: units.gu(2) }
        spacing: units.gu(2)
        Label { text: "Lomiri Tweak Tool"; textSize: Label.Large; font.bold: true }
        Label {
            width: parent.width
            wrapMode: Text.WordWrap
            text: i18n.tr("Settings for Lomiri on AndroLomiri. Modelled on UT Tweak Tool by Stefano Verzegnassi, which is licensed under the GPL 3.")
        }
    }
}
