import QtQuick 2.12
import Lomiri.Components 1.3

// A titled slider row, laid out as the UBports SlotsLayout guide describes: the title lives in a
// layout, the full-width slider is its sibling underneath, and the row is as tall as both. (A
// slider anchored over a layout of fixed height lands on top of the text and loses the touches.)
ListItem {
    id: row

    property string label
    property string description
    property string unit
    property alias minimumValue: slider.minimumValue
    property alias maximumValue: slider.maximumValue
    property real value
    property real step: 1
    /// Sent when the finger is lifted, with the value rounded to `step`.
    signal committed(real value)

    function snap(v) { return Math.round(v / step) * step }
    function show(v) { return (step < 1 ? snap(v).toFixed(2) : Math.round(snap(v))) + unit }

    divider.visible: false
    height: layout.height + slider.height + units.gu(1)

    // Not a binding: the slider owns the value while it is being dragged.
    onValueChanged: if (!slider.pressed) slider.value = value

    ListItemLayout {
        id: layout
        title.text: row.label + ": " + row.show(slider.value)
        subtitle.text: row.description
        subtitle.maximumLineCount: 3
    }

    Slider {
        id: slider
        anchors {
            top: layout.bottom
            left: parent.left
            right: parent.right
            leftMargin: units.gu(2)
            rightMargin: units.gu(2)
        }
        live: true
        stepSize: row.step
        function formatValue(v) { return row.show(v) }
        onPressedChanged: if (!pressed) row.committed(row.snap(value))
        Component.onCompleted: value = row.value
    }
}
