import QtQuick 2.12
import Lomiri.Components 1.3

Page {
    header: PageHeader { id: header; title: i18n.tr("Lomiri Tweak Tool") }

    ListModel { id: entries }

    Component.onCompleted: {
        backend.pages().forEach(function (p) {
            entries.append({ section: "Lomiri", title: p.title, subtitle: p.subtitle, page: "SettingsPage.qml", pageId: p.id })
        })
        entries.append({ section: "AndroLomiri", title: "Scaling", subtitle: "How large the whole interface is", page: "Scaling.qml", pageId: "" })
        entries.append({ section: "AndroLomiri", title: "Session", subtitle: "Sound, graphics and device mode", page: "Session.qml", pageId: "" })
        entries.append({ section: "About", title: "About", subtitle: "Version and credits", page: "About.qml", pageId: "" })
    }

    ListView {
        anchors { top: header.bottom; left: parent.left; right: parent.right; bottom: parent.bottom }
        clip: true
        model: entries
        section.property: "section"
        section.delegate: ListItem {
            height: units.gu(4)
            Label {
                anchors { left: parent.left; leftMargin: units.gu(2); verticalCenter: parent.verticalCenter }
                text: section
                font.bold: true
                textSize: Label.Small
            }
        }
        delegate: ListItem {
            onClicked: stack.push(Qt.resolvedUrl(model.page),
                                  model.pageId ? { pageId: model.pageId, title: model.title } : {})
            ListItemLayout {
                title.text: i18n.tr(model.title)
                subtitle.text: i18n.tr(model.subtitle)
                ProgressionSlot {}
            }
        }
    }
}
