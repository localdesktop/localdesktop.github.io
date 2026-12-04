import QtQuick 2.12
import Lomiri.Components 1.3
import Lomiri.Components.ListItems 1.3 as ListItems

// One page of `catalog.py`: a row per setting, drawn according to its kind.
Page {
    id: page

    property string pageId
    property string title
    property var rows: []
    property string error

    header: PageHeader { id: header; title: i18n.tr(page.title) }

    function reload() {
        // Emptied first, so every row is rebuilt from the new values.
        rows = []
        rows = backend.rows(pageId)
    }

    function save(row, value) {
        error = backend.setSetting(pageId, row.schema, row.key, value)
                ? "" : i18n.tr("Could not change \"%1\": the value was not accepted.").arg(row.title)
    }

    Component.onCompleted: reload()

    Flickable {
        anchors { top: header.bottom; left: parent.left; right: parent.right; bottom: parent.bottom }
        clip: true
        contentHeight: column.height

        Column {
            id: column
            width: parent.width

            ListItem {
                visible: page.error !== ""
                height: visible ? errorLabel.height + units.gu(2) : 0
                Label {
                    id: errorLabel
                    anchors { left: parent.left; right: parent.right; margins: units.gu(2); verticalCenter: parent.verticalCenter }
                    wrapMode: Text.WordWrap
                    color: theme.palette.normal.negative
                    text: page.error
                }
            }

            Repeater {
                model: page.rows
                delegate: Loader {
                    property var row: modelData
                    width: column.width
                    sourceComponent: ({ section: sectionRow, bool: switchRow, number: numberRow,
                                        choice: choiceRow, text: textRow, list: textRow })[row.kind]
                }
            }

            ListItem {
                divider.visible: false
                ListItemLayout {
                    title.text: i18n.tr("Reset this page")
                    Button {
                        SlotsLayout.position: SlotsLayout.Trailing
                        text: i18n.tr("Reset")
                        onClicked: { backend.resetPage(page.pageId); page.error = ""; page.reload() }
                    }
                }
            }
        }
    }

    Component {
        id: sectionRow
        ListItem {
            height: units.gu(4)
            Label {
                anchors { left: parent.left; leftMargin: units.gu(2); verticalCenter: parent.verticalCenter }
                text: i18n.tr(row.title)
                font.bold: true
                textSize: Label.Small
            }
        }
    }

    Component {
        id: switchRow
        ListItem {
            height: layout.height
            ListItemLayout {
                id: layout
                title.text: i18n.tr(row.title)
                subtitle.text: row.description
                subtitle.maximumLineCount: 4
                Switch {
                    SlotsLayout.position: SlotsLayout.Trailing
                    checked: row.value
                    onClicked: page.save(row, checked)
                }
            }
        }
    }

    Component {
        id: numberRow
        SliderRow {
            label: i18n.tr(row.title)
            description: row.description
            unit: row.unit
            minimumValue: row.minimum
            maximumValue: row.maximum
            step: row.step
            value: row.value
            onCommitted: page.save(row, value)
        }
    }

    Component {
        id: choiceRow
        Column {
            ListItems.ItemSelector {
                id: selector
                property bool ready: false
                text: i18n.tr(row.title)
                model: row.labels
                containerHeight: Math.min(row.labels.length, 5) * itemHeight
                onSelectedIndexChanged: if (ready && selectedIndex >= 0) page.save(row, row.values[selectedIndex])
                Component.onCompleted: {
                    // A value that is not among the choices (a custom wallpaper) selects nothing new.
                    selectedIndex = Math.max(0, row.values.indexOf(row.value))
                    ready = true
                }
            }
            Label {
                visible: row.description !== ""
                x: units.gu(2)
                width: parent.width - units.gu(4)
                wrapMode: Text.WordWrap
                textSize: Label.Small
                text: row.description
            }
        }
    }

    Component {
        id: textRow
        ListItem {
            height: fields.height + units.gu(2)
            Column {
                id: fields
                anchors { left: parent.left; right: parent.right; margins: units.gu(2); verticalCenter: parent.verticalCenter }
                spacing: units.gu(0.5)
                Label { text: i18n.tr(row.title) }
                Label {
                    visible: text !== ""
                    width: parent.width
                    wrapMode: Text.WordWrap
                    textSize: Label.Small
                    text: row.description
                }
                TextField {
                    width: parent.width
                    property string saved: row.value
                    text: row.value
                    inputMethodHints: Qt.ImhNoAutoUppercase | Qt.ImhNoPredictiveText
                    function apply() {
                        if (text !== saved) { saved = text; page.save(row, text) }
                    }
                    onAccepted: apply()
                    onActiveFocusChanged: if (!activeFocus) apply()
                }
            }
        }
    }
}
