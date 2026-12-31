// Lo escribe miau-shell con los colores de tu tema: los cambios a mano se pierden
import QtQuick
import org.kde.plasma.core as PlasmaCore
import org.kde.kwin as KWin
import org.kde.kirigami as Kirigami

KWin.TabBoxSwitcher {
    id: tabBox

    readonly property color glass: "@GLASS@"
    readonly property color ink: "@INK@"
    readonly property color accent: "@ACCENT@"
    readonly property real round: @ROUND@

    Instantiator {
        active: tabBox.visible
        delegate: PlasmaCore.Dialog {
            location: PlasmaCore.Types.Floating
            backgroundHints: PlasmaCore.Dialog.NoBackground
            flags: Qt.ToolTip | Qt.X11BypassWindowManagerHint
            visible: true
            x: tabBox.screenGeometry.x + (tabBox.screenGeometry.width - panel.width) / 2
            y: tabBox.screenGeometry.y + (tabBox.screenGeometry.height - panel.height) / 2

            mainItem: Rectangle {
                id: panel

                readonly property int cardWidth: 236
                readonly property int pictureHeight: Math.round((cardWidth - 20) * tabBox.screenGeometry.height / tabBox.screenGeometry.width)
                readonly property int cardHeight: pictureHeight + 54
                readonly property int most: Math.max(1, Math.floor((tabBox.screenGeometry.width * 0.92 - 24) / cardWidth))
                readonly property int columns: Math.max(1, Math.min(most, grid.count))
                readonly property int rows: Math.max(1, Math.ceil(grid.count / columns))

                width: columns * cardWidth + 24
                height: Math.min(rows * cardHeight + 24, tabBox.screenGeometry.height * 0.86)
                radius: 24 * tabBox.round
                color: Qt.rgba(tabBox.glass.r, tabBox.glass.g, tabBox.glass.b, 0.93)
                border.width: 1
                border.color: Qt.rgba(tabBox.ink.r, tabBox.ink.g, tabBox.ink.b, 0.14)

                GridView {
                    id: grid
                    anchors.fill: parent
                    anchors.margins: 12
                    clip: true
                    focus: true
                    model: tabBox.model
                    currentIndex: tabBox.currentIndex
                    onCurrentIndexChanged: tabBox.currentIndex = grid.currentIndex
                    cellWidth: panel.cardWidth
                    cellHeight: panel.cardHeight
                    keyNavigationWraps: true
                    highlightMoveDuration: 0
                    highlight: Rectangle {
                        radius: 16 * tabBox.round
                        color: Qt.rgba(tabBox.accent.r, tabBox.accent.g, tabBox.accent.b, 0.30)
                    }

                    delegate: MouseArea {
                        id: card
                        width: grid.cellWidth
                        height: grid.cellHeight
                        hoverEnabled: true
                        Accessible.name: model.caption
                        Accessible.role: Accessible.ListItem
                        onClicked: tabBox.model.activate(index)

                        Rectangle {
                            anchors.fill: parent
                            radius: 16 * tabBox.round
                            color: Qt.rgba(tabBox.ink.r, tabBox.ink.g, tabBox.ink.b, 0.08)
                            visible: card.containsMouse && !card.GridView.isCurrentItem
                        }
                        Item {
                            id: picture
                            anchors { left: parent.left; right: parent.right; top: parent.top; margins: 10 }
                            height: panel.pictureHeight
                            KWin.WindowThumbnail {
                                anchors.fill: parent
                                wId: windowId
                            }
                        }
                        Kirigami.Icon {
                            id: face
                            anchors { left: parent.left; leftMargin: 12; top: picture.bottom; topMargin: 8 }
                            width: 24
                            height: 24
                            source: model.icon
                        }
                        Text {
                            anchors { left: face.right; leftMargin: 8; right: parent.right; rightMargin: 12; verticalCenter: face.verticalCenter }
                            text: model.caption
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            color: tabBox.ink
                            font.pixelSize: 13
                            font.weight: card.GridView.isCurrentItem ? Font.DemiBold : Font.Normal
                        }
                        Rectangle {
                            anchors { right: parent.right; top: parent.top; margins: 14 }
                            width: 24
                            height: 24
                            radius: 12
                            color: closer.containsMouse ? "#DC2626" : Qt.rgba(tabBox.glass.r, tabBox.glass.g, tabBox.glass.b, 0.85)
                            visible: model.closeable && (card.containsMouse || closer.containsMouse)
                            Text {
                                anchors.centerIn: parent
                                text: "×"
                                font.pixelSize: 17
                                color: tabBox.ink
                            }
                            MouseArea {
                                id: closer
                                anchors.fill: parent
                                hoverEnabled: true
                                onClicked: tabBox.model.close(index)
                            }
                        }
                    }
                }

                Text {
                    anchors.centerIn: parent
                    text: "No hay ventanas abiertas"
                    color: tabBox.ink
                    font.pixelSize: 14
                    visible: grid.count === 0
                }

                Keys.onPressed: event => {
                    switch (event.key) {
                    case Qt.Key_Left: grid.moveCurrentIndexLeft(); break;
                    case Qt.Key_Right: grid.moveCurrentIndexRight(); break;
                    case Qt.Key_Up: grid.moveCurrentIndexUp(); break;
                    case Qt.Key_Down: grid.moveCurrentIndexDown(); break;
                    default: return;
                    }
                    event.accepted = true;
                }
            }
        }
    }
}
