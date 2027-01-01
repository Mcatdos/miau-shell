// Runs inside KWin while the TV mode is open. It keeps Steam behind, puts the game in front as soon as it has a
// window, comes back to the TV mode when it closes and tells the shell when its taskbar is in the way.
// What the TV mode is doing is said by the title of its window, see front.rs.
"use strict";

const TV = "dev.obed.miautv";
const OPENING = "Modo TV: abriendo";
const STEAM = "Modo TV: Steam";
// Milliseconds
const NEW = 2500;
const ENDING = 5000;

let tv = null;
let games = [];
// The windows that have already been looked at, and when they came
let born = new Map();
// The TV mode or one of its games has the keyboard
let inFront = false;
let lostAt = 0;
let endedAt = 0;
let away = null;
let wanted = null;
// Steam asks for the keyboard again and again in some of its windows
let sent = [];
const timers = [];

const named = w => String(w.resourceClass).toLowerCase();
const isTv = w => named(w) === TV;
const isSteam = w => /^(steam|steamwebhelper|zenity)$/.test(named(w));
const isShell = w => named(w).startsWith("dev.obed.miau") || named(w) === "miau-shell";
const isGame = w => games.includes(w);
const isWindow = w => w.normalWindow || w.dialog || w.utility || w.fullScreen;
const opening = () => tv !== null && tv.caption.startsWith(OPENING);
const wantsSteam = () => tv !== null && tv.caption.startsWith(STEAM);
const since = t => Date.now() - t;

function later(ms, run) {
    const t = new QTimer();
    timers.push(t);
    t.singleShot = true;
    t.timeout.connect(() => {
        timers.splice(timers.indexOf(t), 1);
        run();
    });
    t.start(ms);
}

function tellShell(on) {
    wanted = on;
    // It comes back only if it is for good: between two windows of a game it would blink
    if (on || tv === null) tellNow();
    else later(200, tellNow);
}

function tellNow() {
    const on = wanted;
    if (away === on) return;
    away = on;
    callDBus("dev.obed.MiauShell", "/dev/obed/MiauShell", "org.freedesktop.Application", "ActivateAction", "tv-front", [on ? "on" : "off"], {});
}

function bring(w) {
    if (!w || w.deleted) return;
    if (w.minimized) w.minimized = false;
    workspace.raiseWindow(w);
    workspace.activeWindow = w;
}

function bringOurs() {
    bring(games.length > 0 ? games[games.length - 1] : tv);
}

// Over everything only while there is nothing else to see
function arrange() {
    if (tv === null) return;
    const over = opening() && games.length === 0 && inFront;
    if (tv.keepAbove !== over) tv.keepAbove = over;
}

function adopt(w) {
    tv = w;
    inFront = true;
    w.captionChanged.connect(() => {
        if (tv !== w) return;
        arrange();
        if (wantsSteam()) {
            const theirs = workspace.stackingOrder.filter(o => isSteam(o) && isWindow(o));
            if (theirs.length > 0) bring(theirs[theirs.length - 1]);
        }
    });
    arrange();
    tellShell(true);
}

function belongs(w) {
    if (/^steam_(app|proton)/.test(named(w))) return true;
    if (games.some(g => (g.pid > 0 && g.pid === w.pid) || (named(g) !== "" && named(g) === named(w)))) return true;
    return opening() && games.length === 0;
}

function added(w) {
    if (isTv(w)) return w === tv ? undefined : adopt(w);
    if (tv === null || isShell(w) || born.has(w)) return;
    born.set(w, Date.now());
    if (isSteam(w)) {
        // It may be over the others without having the keyboard
        if (inFront && !wantsSteam()) bringOurs();
        return;
    }
    if (isWindow(w) && !isGame(w) && belongs(w)) {
        games.push(w);
        inFront = true;
        arrange();
        bring(w);
        tellShell(true);
    }
}

function activated(w) {
    if (tv === null || !w) return;
    // Some get the keyboard before they are announced
    if (!old.has(w)) added(w);
    if (w === tv || isGame(w)) {
        inFront = true;
        arrange();
        return tellShell(true);
    }
    if (isShell(w) || !isWindow(w)) return;
    if (isSteam(w)) {
        const uninvited = (opening() && games.length === 0) || since(born.get(w) || 0) < NEW || since(endedAt) < ENDING;
        if (inFront && !wantsSteam() && uninvited) {
            sent = sent.filter(t => since(t) < 10000);
            if (sent.length < 30) {
                sent.push(Date.now());
                bringOurs();
            }
        }
        return;
    }
    // Somebody has gone to another program
    if (inFront) lostAt = Date.now();
    inFront = false;
    arrange();
    tellShell(false);
}

function removed(w) {
    born.delete(w);
    old.delete(w);
    if (w === tv) {
        tv = null;
        games = [];
        return tellShell(false);
    }
    if (tv === null || !isGame(w)) return;
    games = games.filter(g => g !== w);
    // The keyboard may have gone to the next one just before
    if (!inFront && since(lostAt) > 400) return;
    inFront = true;
    if (games.length === 0) endedAt = Date.now();
    arrange();
    bringOurs();
    later(250, () => {
        if (tv !== null && inFront && (!workspace.activeWindow || isSteam(workspace.activeWindow))) bringOurs();
    });
}

workspace.windowAdded.connect(added);
workspace.windowActivated.connect(activated);
workspace.windowRemoved.connect(removed);
const old = new Set(workspace.windowList());
workspace.windowList().filter(isTv).forEach(adopt);
