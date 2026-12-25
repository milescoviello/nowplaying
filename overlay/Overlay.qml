pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls as Controls
import Qt.labs.platform as Platform

Window {
    id: hud

    readonly property var paths: Qt.application.arguments.slice(-3)
    readonly property string stateUrl: paths[0]
    readonly property string settingsUrl: paths[1]
    readonly property var statusLines: ({
        idle: "waiting for audio…",
        searching: "listening…",
        paused: "paused"
    })

    property var track: ({ lyrics: [], status: "" })
    property var settings: ({})
    property bool clickThrough: paths[2] === "click-through"
    property real now: Date.now() / 1000
    readonly property real position: track.playing ? Math.max(0, track.anchor_pos + now - track.anchor_wall)
                                                   : track.anchor_pos || 0
    readonly property int line: lineAt(position)

    function lineAt(seconds) {
        var lines = track.lyrics, low = 0, high = lines.length;
        while (low < high) {
            const middle = (low + high) >> 1;
            if (lines[middle][0] <= seconds) low = middle + 1;
            else high = middle;
        }
        return low - 1;
    }

    function clock(seconds) {
        var whole = Math.floor(seconds);
        return Math.floor(whole / 60) + ":" + String(whole % 60).padStart(2, "0");
    }

    function currentLine() {
        if (track.lyrics.length) return line >= 0 && track.lyrics[line][1] || "♪";
        if (track.status === "playing") return track.message || "no synced lyrics";
        return statusLines[track.status] || track.message || (track.status === "error" ? "error" : "…");
    }

    function nextLine() {
        return line + 1 < track.lyrics.length ? track.lyrics[line + 1][1] : "";
    }

    function read(url, use) {
        var request = new XMLHttpRequest();
        request.onreadystatechange = function () {
            if (request.readyState !== XMLHttpRequest.DONE || !request.responseText) return;
            try {
                use(JSON.parse(request.responseText));
            } catch (error) {
                console.warn(url + ": " + error);
            }
        };
        request.open("GET", url);
        request.send();
    }

    function save(changes) {
        settings = Object.assign({}, settings, changes);
        var request = new XMLHttpRequest();
        request.open("PUT", settingsUrl);
        request.send(JSON.stringify(settings, null, 2));
    }

    function setClickThrough(on) {
        clickThrough = on;
        save({ click_through: on });
    }

    function place(saved) {
        var left = Screen.virtualX, top = Screen.virtualY;
        var onScreen = saved && saved[0] >= left && saved[0] < left + Screen.width
                       && saved[1] >= top && saved[1] < top + Screen.height;
        x = onScreen ? saved[0] : left + (Screen.desktopAvailableWidth - width) / 2;
        y = onScreen ? saved[1] : top + Screen.desktopAvailableHeight - height - 12;
    }

    title: "nowplaying overlay"
    width: 880
    height: 132
    minimumWidth: width
    maximumWidth: width
    minimumHeight: height
    maximumHeight: height
    visible: true
    color: "transparent"
    flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
           | (clickThrough ? Qt.WindowTransparentForInput : 0)

    Component.onCompleted: {
        place(null);
        read(settingsUrl, function (saved) {
            settings = saved;
            clickThrough = clickThrough || saved.click_through === true;
            place(saved.pos);
        });
    }

    Timer {
        interval: 250
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: hud.read(hud.stateUrl, state => hud.track = state)
    }

    Timer {
        interval: 33
        running: hud.visible
        repeat: true
        onTriggered: hud.now = Date.now() / 1000
    }

    Rectangle {
        anchors.fill: parent
        radius: 18
        color: Qt.rgba(12 / 255, 12 / 255, 16 / 255, 214 / 255)
    }

    Rectangle {
        anchors.fill: parent
        radius: 18
        color: "transparent"
        border.color: Qt.rgba(190 / 255, 120 / 255, 1, 70 / 255)
    }

    component Words: Text {
        property real baselineAt
        x: 24
        y: baselineAt - baselineOffset
        width: hud.width - 48
        elide: Text.ElideRight
        maximumLineCount: 1
        textFormat: Text.PlainText
        font.family: "Noto Sans"
    }

    Words {
        baselineAt: 30
        font.pointSize: 10
        font.weight: Font.DemiBold
        color: Qt.rgba(150 / 255, 200 / 255, 1, 220 / 255)
        text: "♪  " + (hud.track.title ? hud.track.artist + " — " + hud.track.title : "nowplaying")
              + (hud.track.duration ? "   ·   " + hud.clock(hud.position) + " / " + hud.clock(hud.track.duration) : "")
    }

    Words {
        baselineAt: 74
        font.pointSize: 19
        font.weight: Font.Bold
        color: Qt.rgba(1, 1, 1, 245 / 255)
        text: hud.currentLine()
    }

    Words {
        baselineAt: 104
        font.pointSize: 12
        color: Qt.rgba(190 / 255, 190 / 255, 200 / 255, 150 / 255)
        text: hud.nextLine()
    }

    Rectangle {
        visible: hud.track.duration > 0
        x: 24
        y: hud.height - 13
        height: 2
        width: (hud.width - 48) * Math.min(1, hud.position / (hud.track.duration || 1))
        color: Qt.rgba(190 / 255, 120 / 255, 1, 170 / 255)
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        onPressed: mouse => {
            if (mouse.button === Qt.RightButton) menu.popup();
            else if (hud.startSystemMove()) moved.restart();
        }
    }

    Timer {
        id: moved
        interval: 1000
        onTriggered: hud.save({ pos: [hud.x, hud.y] })
    }
    onXChanged: if (moved.running) moved.restart()
    onYChanged: if (moved.running) moved.restart()

    Controls.Menu {
        id: menu
        popupType: Controls.Popup.Window

        Controls.MenuItem {
            text: "Click-through (unlock from tray)"
            checkable: true
            checked: hud.clickThrough
            onTriggered: hud.setClickThrough(!hud.clickThrough)
        }
        Controls.MenuItem {
            text: "Reset position"
            onTriggered: {
                hud.save({ pos: undefined, click_through: undefined });
                hud.place(null);
            }
        }
        Controls.MenuSeparator {}
        Controls.MenuItem {
            text: "Quit overlay"
            onTriggered: Qt.quit()
        }
    }

    Platform.SystemTrayIcon {
        visible: true
        icon.source: Qt.resolvedUrl("nowplaying-overlay.svg")
        tooltip: "nowplaying"
        menu: Platform.Menu {
            visible: false
            Platform.MenuItem {
                text: "Show / hide overlay"
                onTriggered: hud.visible = !hud.visible
            }
            Platform.MenuItem {
                text: "Click-through"
                checkable: true
                checked: hud.clickThrough
                onTriggered: hud.setClickThrough(!hud.clickThrough)
            }
            Platform.MenuSeparator {}
            Platform.MenuItem {
                text: "Quit"
                onTriggered: Qt.quit()
            }
        }
    }
}
