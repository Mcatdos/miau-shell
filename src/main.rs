mod apps;
mod bubble_physics;
mod clipboard;
mod context_menu;
mod desktop;
mod glass_panel;
mod hotkey;
mod icons;
mod kwin_capture;
mod kwin_glass_bridge;
mod launcher;
mod liquid_glass;
mod notifications;
mod overflow_drawer;
mod plasma_import;
mod popup;
mod plasmoids;
mod quick_panel;
mod settings;
mod state;
mod sys_control;
mod taskbar;
mod tray;
mod wallpaper;
mod window_preview;
mod windows;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

const APP_ID: &str = "dev.obed.MiauShell";

const APP_CSS: &str = r#"
window.transparent-window {
    background: transparent;
}

/* Prevent Breeze-Dark negative scrollbar slider margins from triggering GtkGizmo -2 warnings */
scrollbar slider {
    min-width: 6px;
    min-height: 6px;
    margin: 0px;
}

gridview.launcher-grid {
    background: transparent;
}

gridview.launcher-grid > child {
    background: transparent;
    padding: 4px;
}

gridview.launcher-grid > child:hover,
gridview.launcher-grid > child:selected {
    background: transparent;
}

.tray-box {
    padding: 0 2px;
}

.tray-btn {
    background: transparent;
    border: none;
    border-radius: 9999px;
    padding: 4px;
    min-width: 26px;
    min-height: 26px;
    transition: transform 140ms ease, background 120ms ease;
}

.tray-btn:hover {
    background: rgba(255, 255, 255, 0.22);
    transform: scale(1.14);
}

.dock-dragging-source {
    opacity: 0.16;
    transform: scale(0.70);
}

.dock-drag-ghost {
    background: rgba(56, 189, 248, 0.28);
    border: 1.5px solid rgba(125, 211, 252, 0.85);
    border-radius: 14px;
    padding: 5px;
    box-shadow: 0 10px 24px rgba(0, 0, 0, 0.45), 0 0 14px rgba(56, 189, 248, 0.45);
    transform: scale(1.16);
}

.dock-scroll {
    background: transparent;
}

.dock-btn {
    background: transparent;
    border: none;
    border-radius: 12px;
    padding: 4px 6px;
    color: rgba(255, 255, 255, 0.95);
    transition: transform 180ms cubic-bezier(0.22, 1.0, 0.36, 1.0), background 140ms ease;
}

.dock-btn:hover {
    background: rgba(255, 255, 255, 0.20);
}

.dock-cap-btn {
    border-radius: 9999px;
    padding: 4px;
}

.dock-cap-btn:hover {
    background: rgba(255, 255, 255, 0.24);
    transform: scale(1.06);
}

.launcher-click-catcher {
    background: rgba(0, 0, 0, 0.01);
}

.task-btn {
    transition: transform 190ms cubic-bezier(0.22, 1.0, 0.36, 1.0), background 140ms ease, box-shadow 160ms ease;
}

.task-btn:hover {
    transform: translateY(-5px) scale(1.22);
    background: rgba(255, 255, 255, 0.24);
    box-shadow: 0 6px 14px rgba(0, 0, 0, 0.28);
}

.dock-scrolling-pop .task-btn {
    transform: translateY(-3px) scale(1.08);
}

.dock-scrolling-pop .task-btn:hover {
    transform: translateY(-7px) scale(1.26);
}

.dock-scroll-arrow {
    background: rgba(255, 255, 255, 0.14);
    border: none;
    border-radius: 10px;
    min-width: 22px;
    min-height: 28px;
    padding: 0 4px;
    font-size: 16px;
    font-weight: 800;
    color: rgba(255, 255, 255, 0.92);
    transition: all 120ms ease;
}

.dock-scroll-arrow:hover {
    background: rgba(255, 255, 255, 0.28);
    transform: scale(1.10);
}

.dock-scroll-arrow-dim {
    opacity: 0.24;
}

.light-glass-text .dock-scroll-arrow {
    background: rgba(0, 0, 0, 0.08);
    color: rgba(20, 20, 24, 0.90);
}

.dock-btn:active {
    background: rgba(255, 255, 255, 0.28);
}

.task-running {
    background: rgba(255, 255, 255, 0.08);
}

.task-active {
    background: rgba(255, 255, 255, 0.24);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.28);
}

.task-minimized {
    opacity: 0.65;
}

.dock-drop-target {
    background: rgba(56, 189, 248, 0.30);
    box-shadow: inset 3px 0 0 #38BDF8, 0 0 0 1px rgba(56, 189, 248, 0.65);
}

.task-title {
    font-size: 12px;
    font-weight: 500;
    color: rgba(255, 255, 255, 0.94);
}

.task-dot-active {
    min-width: 14px;
    min-height: 3px;
    border-radius: 2px;
    background: #38BDF8;
}

.task-dot-open {
    min-width: 5px;
    min-height: 3px;
    border-radius: 2px;
    background: rgba(255, 255, 255, 0.72);
}

.light-glass-text .dock-btn,
.light-glass-text .dock-time,
.light-glass-text .dock-date,
.light-glass-text .task-title,
.light-glass-text .app-tile-label,
.light-glass-text .launcher-hint,
.light-glass-text .desktop-widget-header,
.light-glass-text .widget-clock-time,
.light-glass-text .widget-clock-date,
.light-glass-text .widget-stat,
.light-glass-text .widget-media-title,
.light-glass-text .widget-media-artist {
    color: rgba(20, 20, 24, 0.92);
}

.light-glass-text .dock-btn:hover {
    background: rgba(0, 0, 0, 0.10);
}

.light-glass-text .task-active {
    background: rgba(0, 0, 0, 0.14);
}

.light-glass-text .task-dot-open {
    background: rgba(20, 20, 24, 0.55);
}

.dock-sep {
    background: rgba(255, 255, 255, 0.25);
    min-width: 1px;
    margin-top: 6px;
    margin-bottom: 6px;
}

.dock-clock {
    padding-left: 6px;
    padding-right: 6px;
}

.dock-time {
    font-weight: 700;
    font-size: 13px;
    color: rgba(255, 255, 255, 0.96);
}

.dock-date {
    font-size: 10px;
    color: rgba(255, 255, 255, 0.72);
}

.launcher-search {
    background: rgba(255, 255, 255, 0.16);
    color: white;
    border: 1px solid rgba(255, 255, 255, 0.24);
    border-radius: 14px;
    padding: 4px 10px;
    min-height: 36px;
}

.light-glass-text .launcher-search {
    background: rgba(255, 255, 255, 0.55);
    color: #1c1c1e;
    border-color: rgba(0, 0, 0, 0.16);
}

.launcher-pill-btn {
    background: rgba(255, 255, 255, 0.16);
    color: white;
    border: 1px solid rgba(255, 255, 255, 0.22);
    border-radius: 14px;
    padding: 4px 12px;
}

.launcher-pill-btn:hover {
    background: rgba(255, 255, 255, 0.26);
}

.light-glass-text .launcher-pill-btn {
    background: rgba(0, 0, 0, 0.08);
    color: #1c1c1e;
    border-color: rgba(0, 0, 0, 0.14);
}

.launcher-hint {
    font-size: 11px;
    color: rgba(255, 255, 255, 0.70);
}

.launcher-drag-bar {
    padding: 2px 4px;
}

.launcher-title {
    font-size: 15px;
    font-weight: 800;
    color: rgba(255, 255, 255, 0.96);
}

.launcher-chip {
    background: rgba(255, 255, 255, 0.12);
    color: rgba(255, 255, 255, 0.90);
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: 14px;
    padding: 3px 10px;
    font-size: 12px;
}

.launcher-chip:hover {
    background: rgba(255, 255, 255, 0.22);
}

.launcher-chip-active {
    background: #0A84FF;
    color: white;
    border-color: #38BDF8;
}

.launcher-cat-header {
    font-size: 13px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.88);
    margin-top: 6px;
}

.launcher-date-badge {
    font-size: 10px;
    color: rgba(255, 255, 255, 0.65);
}

.light-glass-text .launcher-title,
.light-glass-text .launcher-cat-header {
    color: rgba(20, 20, 24, 0.94);
}

.light-glass-text .launcher-chip {
    background: rgba(0, 0, 0, 0.08);
    color: #1c1c1e;
    border-color: rgba(0, 0, 0, 0.14);
}

.light-glass-text .launcher-chip-active {
    background: #0A84FF;
    color: white;
}

.light-glass-text .launcher-date-badge {
    color: rgba(20, 20, 24, 0.62);
}

.launcher-scroll {
    background: transparent;
}

.app-tile {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 16px;
    padding: 4px;
    transition: background 110ms ease, transform 170ms cubic-bezier(0.22, 1.0, 0.36, 1.0), border-color 110ms ease;
}

.app-tile:hover {
    background: rgba(255, 255, 255, 0.20);
    border-color: rgba(255, 255, 255, 0.30);
    transform: translateY(-2px) scale(1.04);
}

.launcher-scrolling .app-tile {
    transform: scale(0.97);
}

.launcher-scrolling .app-tile:hover {
    transform: translateY(-2px) scale(1.03);
}

.qp-drag-pill {
    min-width: 42px;
    min-height: 4px;
    border-radius: 9999px;
    background: rgba(255, 255, 255, 0.34);
    margin-bottom: 2px;
}

.light-glass-text .qp-drag-pill {
    background: rgba(15, 23, 42, 0.24);
}

.app-tile-pinned {
    border-color: rgba(10, 132, 255, 0.65);
}

.app-tile-label {
    font-size: 12px;
    color: rgba(255, 255, 255, 0.94);
}

.desktop-widget-card {
    border-radius: 36px;
}

.desktop-widget-bubble {
    border-radius: 36px;
}

.desktop-widget-header {
    font-size: 11px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.72);
}

.desktop-widget-close {
    background: rgba(255, 255, 255, 0.10);
    border: none;
    min-width: 22px;
    min-height: 22px;
    padding: 0 5px;
    border-radius: 9999px;
    color: rgba(255, 255, 255, 0.65);
}

.desktop-widget-close:hover {
    background: rgba(255, 69, 58, 0.75);
    color: white;
}

.widget-clock-time {
    font-size: 38px;
    font-weight: 800;
    color: rgba(255, 255, 255, 0.98);
}

.widget-clock-date {
    font-size: 13px;
    color: rgba(255, 255, 255, 0.80);
}

.widget-stat {
    font-size: 14px;
    font-weight: 600;
    color: rgba(255, 255, 255, 0.92);
}

.widget-media-title {
    font-size: 14px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.96);
}

.widget-media-artist {
    font-size: 12px;
    color: rgba(255, 255, 255, 0.76);
}

.widget-note-view {
    background: transparent;
    color: rgba(255, 255, 255, 0.94);
    font-size: 13px;
}

.widget-note-view text {
    background: transparent;
    color: inherit;
}

.settings-title {
    font-size: 24px;
    font-weight: 800;
}

.settings-section {
    font-size: 13px;
    font-weight: 700;
    color: #0A84FF;
}

.settings-sub {
    font-size: 14px;
    font-weight: 700;
    opacity: 0.85;
}

.settings-hint, .settings-subtext, .settings-value {
    font-size: 12px;
    opacity: 0.72;
}

.preview-frame {
    border-radius: 16px;
}

.chip-btn {
    border-radius: 18px;
    padding: 5px 13px;
    border: 1px solid #0A84FF;
    color: #0A84FF;
    background: transparent;
}

.chip-selected {
    background: #0A84FF;
    color: white;
}

.link-btn {
    color: #0A84FF;
    border-radius: 12px;
}

.danger-btn {
    color: #FF453A;
    border-radius: 12px;
}

.glass-ctx-title {
    font-size: 13px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.96);
}

.glass-ctx-subtitle {
    font-size: 11px;
    color: rgba(255, 255, 255, 0.68);
}

.glass-ctx-sep {
    background: rgba(255, 255, 255, 0.20);
    min-height: 1px;
}

.glass-ctx-item {
    background: transparent;
    border: none;
    border-radius: 10px;
    padding: 7px 10px;
    color: rgba(255, 255, 255, 0.94);
    font-size: 13px;
    transition: all 100ms ease;
}

.glass-ctx-item:hover {
    background: rgba(255, 255, 255, 0.20);
}

.glass-ctx-destructive {
    color: #FF6961;
}

.glass-ctx-destructive:hover {
    background: rgba(255, 69, 58, 0.28);
    color: white;
}

.light-glass-text .glass-ctx-title,
.light-glass-text .glass-ctx-item {
    color: rgba(20, 20, 24, 0.94);
}

.light-glass-text .glass-ctx-subtitle {
    color: rgba(20, 20, 24, 0.64);
}

.light-glass-text .glass-ctx-sep {
    background: rgba(0, 0, 0, 0.14);
}

.light-glass-text .glass-ctx-item:hover {
    background: rgba(0, 0, 0, 0.10);
}

.light-glass-text .glass-ctx-destructive {
    color: #D70015;
}

/* ── PlasmaShell-style System Status Pill (High Contrast over Liquid Glass) ── */
.sys-pill {
    background: rgba(12, 16, 26, 0.34);
    border: 1px solid rgba(255, 255, 255, 0.22);
    border-radius: 9999px;
    padding: 2px 6px;
}

.light-glass-text .sys-pill {
    background: rgba(255, 255, 255, 0.48);
    border-color: rgba(15, 23, 42, 0.16);
}

.sys-btn {
    background: transparent;
    border: none;
    border-radius: 9999px;
    padding: 4px 6px;
    min-width: 26px;
    min-height: 26px;
    color: #FFFFFF;
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.65);
    transition: background 120ms ease, transform 130ms ease;
}

.sys-btn:hover {
    background: rgba(255, 255, 255, 0.24);
    transform: scale(1.08);
}

.light-glass-text .sys-btn {
    color: #0F172A;
    text-shadow: 0 1px 1px rgba(255, 255, 255, 0.65);
}

.light-glass-text .sys-btn:hover {
    background: rgba(15, 23, 42, 0.12);
}

.sys-bat-pct {
    font-size: 11px;
    font-weight: 700;
    color: #FFFFFF;
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.72);
}

.light-glass-text .sys-bat-pct {
    color: #0F172A;
    text-shadow: none;
}

.sys-notif-badge {
    background: #38BDF8;
    color: #08121E;
    font-size: 10px;
    font-weight: 800;
    border-radius: 9999px;
    padding: 1px 5px;
    min-width: 14px;
}

.dock-time {
    text-shadow: 0 1px 3px rgba(0, 0, 0, 0.65);
}

.dock-date {
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.60);
}

.light-glass-text .dock-time,
.light-glass-text .dock-date {
    text-shadow: 0 1px 1px rgba(255, 255, 255, 0.55);
}

/* ── Legible Liquid Glass Quick Panel (Audio / Network / Power / BT / Notifications / Clipboard) ── */
.qp-shell {
    padding: 14px;
    border-radius: 22px;
    background: transparent;
    border: none;
}

.light-glass-text .qp-shell {
    background: transparent;
    border: none;
}

.qp-nav-bar {
    background: rgba(0, 0, 0, 0.28);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 14px;
    padding: 3px;
}

.light-glass-text .qp-nav-bar {
    background: rgba(15, 23, 42, 0.08);
    border-color: rgba(15, 23, 42, 0.10);
}

.qp-nav-btn {
    background: transparent;
    border: none;
    border-radius: 11px;
    padding: 6px 4px;
    color: rgba(255, 255, 255, 0.86);
    font-size: 11px;
    font-weight: 600;
    transition: all 120ms ease;
}

.qp-nav-btn:hover {
    background: rgba(255, 255, 255, 0.14);
    color: #FFFFFF;
}

.qp-nav-active {
    background: rgba(56, 189, 248, 0.34);
    border: 1px solid rgba(125, 211, 252, 0.65);
    color: #FFFFFF;
}

.light-glass-text .qp-nav-btn {
    color: rgba(15, 23, 42, 0.80);
}

.light-glass-text .qp-nav-active {
    background: rgba(14, 165, 233, 0.22);
    border-color: rgba(2, 132, 199, 0.55);
    color: #0369A1;
}

.qp-seg-bar {
    background: rgba(0, 0, 0, 0.26);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 12px;
    padding: 3px;
}

.light-glass-text .qp-seg-bar {
    background: rgba(15, 23, 42, 0.08);
    border-color: rgba(15, 23, 42, 0.10);
}

.qp-seg-btn {
    background: transparent;
    border: none;
    border-radius: 9px;
    padding: 5px 10px;
    font-size: 12px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.82);
}

.qp-seg-active {
    background: rgba(255, 255, 255, 0.22);
    color: #FFFFFF;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.25);
}

.light-glass-text .qp-seg-btn {
    color: rgba(15, 23, 42, 0.78);
}

.light-glass-text .qp-seg-active {
    background: rgba(255, 255, 255, 0.90);
    color: #0F172A;
}

.qp-card, .qp-row-item {
    background: rgba(16, 22, 36, 0.62);
    border: 1px solid rgba(255, 255, 255, 0.15);
    border-radius: 14px;
    padding: 10px 12px;
}

.qp-card-active {
    border-color: rgba(56, 189, 248, 0.65);
    background: rgba(20, 36, 56, 0.68);
}

.light-glass-text .qp-card,
.light-glass-text .qp-row-item {
    background: rgba(255, 255, 255, 0.76);
    border-color: rgba(15, 23, 42, 0.12);
}

.light-glass-text .qp-card-active {
    background: rgba(224, 242, 254, 0.88);
    border-color: rgba(2, 132, 199, 0.50);
}

.qp-section {
    font-size: 10px;
    font-weight: 800;
    letter-spacing: 0.7px;
    color: #7DD3FC;
}

.light-glass-text .qp-section {
    color: #0369A1;
}

.qp-title-sm {
    font-size: 14px;
    font-weight: 800;
    color: #FFFFFF;
}

.qp-item-title {
    font-size: 13px;
    font-weight: 700;
    color: #F8FAFC;
}

.qp-body {
    font-size: 12px;
    color: rgba(241, 245, 249, 0.90);
}

.qp-muted {
    font-size: 12px;
    color: rgba(203, 213, 225, 0.86);
}

.qp-muted-sm {
    font-size: 11px;
    color: rgba(203, 213, 225, 0.82);
}

.qp-pct {
    font-size: 12px;
    font-weight: 700;
    color: #E0F2FE;
}

.light-glass-text .qp-title-sm,
.light-glass-text .qp-item-title {
    color: #0F172A;
}

.light-glass-text .qp-body {
    color: #1E293B;
}

.light-glass-text .qp-muted,
.light-glass-text .qp-muted-sm {
    color: #475569;
}

.light-glass-text .qp-pct {
    color: #0369A1;
}

.qp-icon-btn {
    background: rgba(255, 255, 255, 0.12);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 10px;
    padding: 4px 7px;
    color: #FFFFFF;
    min-width: 28px;
    min-height: 28px;
}

.qp-icon-btn:hover {
    background: rgba(255, 255, 255, 0.24);
}

.light-glass-text .qp-icon-btn {
    background: rgba(15, 23, 42, 0.08);
    border-color: rgba(15, 23, 42, 0.14);
    color: #0F172A;
}

.qp-radio-btn {
    background: transparent;
    border: none;
    padding: 2px 4px;
    min-width: 22px;
    font-size: 15px;
    color: rgba(255, 255, 255, 0.55);
}

.qp-radio-on {
    color: #38BDF8;
}

.light-glass-text .qp-radio-btn {
    color: rgba(15, 23, 42, 0.45);
}

.light-glass-text .qp-radio-on {
    color: #0284C7;
}

.qp-pill-btn {
    background: rgba(255, 255, 255, 0.14);
    border: 1px solid rgba(255, 255, 255, 0.20);
    border-radius: 10px;
    padding: 5px 10px;
    font-size: 11px;
    font-weight: 700;
    color: #FFFFFF;
}

.qp-pill-btn:hover {
    background: rgba(255, 255, 255, 0.25);
}

.light-glass-text .qp-pill-btn {
    background: rgba(15, 23, 42, 0.08);
    border-color: rgba(15, 23, 42, 0.16);
    color: #0F172A;
}

.qp-accent-btn {
    background: #0284C7;
    border: 1px solid #38BDF8;
    border-radius: 10px;
    padding: 5px 12px;
    font-size: 12px;
    font-weight: 700;
    color: #FFFFFF;
}

.qp-danger-btn {
    background: rgba(239, 68, 68, 0.72);
    border-color: #F87171;
    color: #FFFFFF;
}

.qp-mode-btn {
    background: rgba(255, 255, 255, 0.10);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 12px;
    padding: 8px 6px;
    color: #F8FAFC;
}

.qp-mode-btn:hover {
    background: rgba(255, 255, 255, 0.20);
}

.qp-mode-active {
    background: rgba(56, 189, 248, 0.34);
    border: 1.5px solid #38BDF8;
    color: #FFFFFF;
}

.light-glass-text .qp-mode-btn {
    background: rgba(15, 23, 42, 0.06);
    border-color: rgba(15, 23, 42, 0.14);
    color: #0F172A;
}

.light-glass-text .qp-mode-active {
    background: rgba(14, 165, 233, 0.22);
    border-color: #0284C7;
    color: #0369A1;
}

.qp-mode-emoji {
    font-size: 17px;
}

.qp-mode-label {
    font-size: 11px;
    font-weight: 700;
}

.qp-badge-ok {
    background: rgba(34, 197, 94, 0.26);
    border: 1px solid rgba(74, 222, 128, 0.55);
    color: #86EFAC;
    border-radius: 9999px;
    padding: 2px 8px;
    font-size: 11px;
    font-weight: 700;
}

.light-glass-text .qp-badge-ok {
    background: rgba(22, 163, 74, 0.14);
    color: #15803D;
}

.qp-slider trough {
    min-height: 6px;
    border-radius: 9999px;
    background: rgba(255, 255, 255, 0.20);
}

.qp-slider highlight {
    min-height: 6px;
    border-radius: 9999px;
    background: linear-gradient(90deg, #0EA5E9, #38BDF8);
}

.qp-slider slider {
    min-width: 16px;
    min-height: 16px;
    border-radius: 9999px;
    background: #FFFFFF;
    border: 2px solid #38BDF8;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.40);
}

.light-glass-text .qp-slider trough {
    background: rgba(15, 23, 42, 0.18);
}

.qp-bat-bar trough {
    min-height: 8px;
    border-radius: 9999px;
    background: rgba(255, 255, 255, 0.18);
}

.qp-bat-bar progress {
    min-height: 8px;
    border-radius: 9999px;
    background: linear-gradient(90deg, #22C55E, #38BDF8);
}

.qp-dropdown > button {
    background: rgba(15, 23, 42, 0.72);
    color: #F8FAFC;
    border: 1px solid rgba(125, 211, 252, 0.40);
    border-radius: 10px;
    padding: 4px 8px;
    font-size: 12px;
    font-weight: 600;
}

.light-glass-text .qp-dropdown > button {
    background: rgba(255, 255, 255, 0.92);
    color: #0F172A;
    border-color: rgba(2, 132, 199, 0.35);
}

.qp-scroll {
    background: transparent;
}

.notif-toast-box {
    padding: 12px 14px;
    border-radius: 18px;
    background: transparent;
    border: none;
}

.light-glass-text .notif-toast-box {
    background: transparent;
    border: none;
}

/* ── Window Hover Previews (Liquid Glass Thumbnails) ── */
.wprev-shell {
    padding: 12px;
    border-radius: 18px;
    background: transparent;
}

.wprev-group-title {
    font-size: 13px;
    font-weight: 800;
    color: #F8FAFC;
}

.light-glass-text .wprev-group-title {
    color: #0F172A;
}

.wprev-count-badge {
    background: rgba(56, 189, 248, 0.26);
    border: 1px solid rgba(125, 211, 252, 0.55);
    color: #E0F2FE;
    border-radius: 9999px;
    padding: 1px 8px;
    font-size: 11px;
    font-weight: 700;
}

.light-glass-text .wprev-count-badge {
    background: rgba(2, 132, 199, 0.14);
    border-color: rgba(2, 132, 199, 0.35);
    color: #0369A1;
}

.wprev-card {
    background: rgba(14, 20, 34, 0.56);
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: 14px;
    padding: 7px;
    transition: background 120ms ease, border-color 120ms ease, transform 140ms ease;
}

.wprev-card:hover {
    background: rgba(24, 34, 54, 0.72);
    border-color: rgba(125, 211, 252, 0.72);
    transform: translateY(-2px);
}

.wprev-card-active {
    border-color: rgba(56, 189, 248, 0.85);
    box-shadow: 0 0 0 1px rgba(56, 189, 248, 0.35);
}

.wprev-card-min {
    opacity: 0.78;
}

.light-glass-text .wprev-card {
    background: rgba(255, 255, 255, 0.72);
    border-color: rgba(15, 23, 42, 0.14);
}

.light-glass-text .wprev-card:hover {
    background: rgba(255, 255, 255, 0.90);
    border-color: rgba(2, 132, 199, 0.65);
}

.wprev-card-title {
    font-size: 12px;
    font-weight: 700;
    color: #F8FAFC;
}

.light-glass-text .wprev-card-title {
    color: #0F172A;
}

.wprev-close-btn {
    background: rgba(255, 255, 255, 0.10);
    border: none;
    border-radius: 9999px;
    min-width: 22px;
    min-height: 22px;
    padding: 0 5px;
    font-size: 11px;
    color: rgba(255, 255, 255, 0.82);
}

.wprev-close-btn:hover {
    background: rgba(239, 68, 68, 0.85);
    color: #FFFFFF;
}

.light-glass-text .wprev-close-btn {
    background: rgba(15, 23, 42, 0.08);
    color: #334155;
}

.wprev-thumb-btn {
    background: transparent;
    border: none;
    padding: 0;
    border-radius: 10px;
}

.wprev-thumb-frame {
    background: rgba(6, 10, 18, 0.48);
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 10px;
    padding: 2px;
}

.light-glass-text .wprev-thumb-frame {
    background: rgba(15, 23, 42, 0.08);
    border-color: rgba(15, 23, 42, 0.12);
}

.wprev-thumb-img {
    border-radius: 8px;
}

.wprev-min-pill {
    background: rgba(255, 255, 255, 0.14);
    color: rgba(255, 255, 255, 0.88);
    border-radius: 9999px;
    padding: 1px 8px;
    font-size: 10px;
    font-weight: 600;
    margin-bottom: 6px;
}

/* ── Show Desktop Right-Edge Toggle Button ── */
.dock-show-desktop-btn {
    background: rgba(255, 255, 255, 0.10);
    border: 1px solid rgba(255, 255, 255, 0.22);
    border-radius: 9999px;
    padding: 4px 7px;
    min-width: 24px;
    min-height: 28px;
    color: rgba(255, 255, 255, 0.92);
    transition: background 140ms ease, border-color 140ms ease, transform 140ms ease;
}

.dock-show-desktop-btn:hover {
    background: rgba(56, 189, 248, 0.30);
    border-color: rgba(125, 211, 252, 0.72);
    transform: scale(1.06);
}

.dock-show-desktop-active {
    background: rgba(56, 189, 248, 0.44);
    border-color: #38BDF8;
    box-shadow: 0 0 10px rgba(56, 189, 248, 0.45);
}

.light-glass-text .dock-show-desktop-btn {
    background: rgba(15, 23, 42, 0.08);
    border-color: rgba(15, 23, 42, 0.18);
    color: #0F172A;
}

.light-glass-text .dock-show-desktop-active {
    background: rgba(14, 165, 233, 0.28);
    border-color: #0284C7;
    color: #0369A1;
}

/* ── Clipboard History Popup ── */
.clip-copy-btn {
    background: transparent;
    border: none;
    padding: 2px;
    border-radius: 10px;
}

.clip-copy-btn:hover {
    background: rgba(255, 255, 255, 0.10);
}

.light-glass-text .clip-copy-btn:hover {
    background: rgba(15, 23, 42, 0.06);
}

.clip-text-preview {
    font-size: 12.5px;
    color: #F8FAFC;
}

.light-glass-text .clip-text-preview {
    color: #0F172A;
}

.clip-img-preview {
    border-radius: 10px;
    background: rgba(0, 0, 0, 0.25);
}

.clip-action-btn {
    background: rgba(255, 255, 255, 0.10);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 8px;
    padding: 2px 7px;
    min-height: 22px;
    font-size: 11px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.88);
}

.clip-action-btn:hover {
    background: rgba(255, 255, 255, 0.22);
}

.clip-copy-pill {
    background: rgba(56, 189, 248, 0.24);
    border-color: rgba(125, 211, 252, 0.52);
    color: #E0F2FE;
}

.clip-copy-pill:hover {
    background: rgba(56, 189, 248, 0.44);
    border-color: #38BDF8;
    color: #FFFFFF;
}

.light-glass-text .clip-copy-pill {
    background: rgba(14, 165, 233, 0.16);
    border-color: rgba(2, 132, 199, 0.42);
    color: #0369A1;
}

.light-glass-text .clip-copy-pill:hover {
    background: rgba(14, 165, 233, 0.30);
    color: #0C4A6E;
}

.clip-pin-active {
    background: rgba(56, 189, 248, 0.28);
    border-color: rgba(125, 211, 252, 0.65);
    color: #E0F2FE;
}

.light-glass-text .clip-action-btn {
    background: rgba(15, 23, 42, 0.08);
    border-color: rgba(15, 23, 42, 0.14);
    color: #0F172A;
}

.light-glass-text .clip-pin-active {
    background: rgba(14, 165, 233, 0.20);
    border-color: rgba(2, 132, 199, 0.50);
    color: #0369A1;
}

/* ── Collapsible Overflow Tab (`▴`) + Per-Section Compact Scales ── */
.dock-overflow-tab {
    background: rgba(255, 255, 255, 0.14);
    border: 1px solid rgba(255, 255, 255, 0.24);
    border-radius: 9999px;
    padding: 3px 7px;
    min-width: 24px;
    min-height: 24px;
    color: #FFFFFF;
    transition: background 120ms ease, transform 130ms ease;
}

.dock-overflow-tab:hover {
    background: rgba(56, 189, 248, 0.34);
    border-color: rgba(125, 211, 252, 0.72);
    transform: translateY(-2px) scale(1.06);
}

.light-glass-text .dock-overflow-tab {
    background: rgba(15, 23, 42, 0.10);
    border-color: rgba(15, 23, 42, 0.18);
    color: #0F172A;
}

.dock-overflow-lbl {
    font-size: 11px;
    font-weight: 800;
}

.overflow-item-btn {
    background: transparent;
    border: none;
    border-radius: 10px;
    padding: 6px 8px;
}

.overflow-item-btn:hover {
    background: rgba(255, 255, 255, 0.16);
}

.light-glass-text .overflow-item-btn:hover {
    background: rgba(15, 23, 42, 0.08);
}

.sys-pill-compact {
    padding: 1px 4px;
}

.sys-pill-compact .sys-btn {
    padding: 2px 4px;
    min-width: 20px;
    min-height: 22px;
}

.dock-clock-sm .dock-time {
    font-size: 11px;
}

.dock-clock-sm .dock-date {
    font-size: 9px;
}

.dock-clock-lg .dock-time {
    font-size: 16px;
}

.dock-clock-lg .dock-date {
    font-size: 11px;
}
"#;

fn detect_primary_monitor(preferred_connector: Option<&str>) -> (Option<gdk::Monitor>, i32, i32, u32, u32) {
    if let Some(display) = gdk::Display::default() {
        let monitors = display.monitors();
        let mut chosen: Option<gdk::Monitor> = None;

        // 1. Honor user's saved monitor preference from Settings
        if let Some(pref) = preferred_connector {
            for i in 0..monitors.n_items() {
                if let Some(obj) = monitors.item(i) {
                    if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                        if mon.connector().map(|c| c == pref).unwrap_or(false) {
                            chosen = Some(mon);
                            break;
                        }
                    }
                }
            }
        }

        // 2. Fallback to monitor at (0,0) or first valid monitor
        if chosen.is_none() {
            for i in 0..monitors.n_items() {
                if let Some(obj) = monitors.item(i) {
                    if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                        let g = mon.geometry();
                        if g.x() == 0 && g.y() == 0 && g.width() > 0 && g.height() > 0 {
                            chosen = Some(mon);
                            break;
                        }
                        if chosen.is_none() && g.width() > 0 && g.height() > 0 {
                            chosen = Some(mon);
                        }
                    }
                }
            }
        }

        if let Some(mon) = chosen {
            let g = mon.geometry();
            return (
                Some(mon),
                g.x(),
                g.y(),
                g.width().max(640) as u32,
                g.height().max(480) as u32,
            );
        }
    }
    (None, 0, 0, 1366, 768)
}

fn main() {
    // Tune glibc allocator before GTK/Wayland spawn threads: cap arenas to 2, mmap >=128 KiB
    // so temporary decoded images/buffers return immediately via munmap(), and trim eagerly.
    state::configure_low_ram_allocator();

    state::choose_renderer();

    let app = gtk4::Application::builder().application_id(APP_ID).build();

    let started = Cell::new(false);
    app.connect_activate(move |app| {
        // Running `miau-shell` again activates this same process: do not build everything twice
        if started.replace(true) {
            return;
        }
        if let Some(display) = gdk::Display::default() {
            let provider = gtk4::CssProvider::new();
            provider.load_from_string(APP_CSS);
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let pre_cfg = liquid_glass::ShellConfig::load();
        let (primary_mon, mx, my, sw, sh) =
            detect_primary_monitor(pre_cfg.monitor_connector.as_deref());
        let primary_conn = primary_mon
            .as_ref()
            .and_then(|m| m.connector().map(|s| s.to_string()));
        let shared = state::AppState::new(pre_cfg, mx, my, sw, sh, primary_conn);
        let shared_tray = tray::TrayManager::new();
        let ctx_menu =
            context_menu::GlassContextMenu::new(app, shared.clone(), primary_mon.as_ref());
        let notif_center =
            notifications::NotificationCenter::new(app, shared.clone(), primary_mon.as_ref());

        // Initialize KWin 6 real-time GPU Liquid Glass shared-memory bridge & version watcher!
        kwin_glass_bridge::sync_config(&shared.borrow().config);
        match kwin_glass_bridge::check_kwin_plugin_status() {
            kwin_glass_bridge::KwinPluginStatus::InstalledInactive(_) => {
                kwin_glass_bridge::try_load_kwin_effect();
            }
            kwin_glass_bridge::KwinPluginStatus::NeedsUpdate {
                kwin_ver,
                plugin_ver,
            } => {
                let _ = std::process::Command::new("notify-send")
                    .args([
                        "-a",
                        "MiauShell",
                        "KWin se actualizó — Liquid Glass GPU",
                        &format!(
                            "KWin ahora es {kwin_ver} (el plugin era {plugin_ver}). Abre Ajustes → Cristal para recompilarlo en 3s."
                        ),
                    ])
                    .spawn();
            }
            _ => {}
        }
        let quick_panel = quick_panel::QuickPanel::new(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            notif_center.clone(),
        );
        let overflow_drawer =
            overflow_drawer::OverflowDrawer::new(app, shared.clone(), primary_mon.as_ref());
        let win_preview =
            window_preview::WindowPreviewPopup::new(app, shared.clone(), primary_mon.as_ref());
        let clipboard_mgr = clipboard::ClipboardManager::start();
        let clipboard_popup = clipboard::ClipboardPopup::new(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            clipboard_mgr,
        );

        // Lazy-create & destroy Settings and Widgets Gallery on demand so idle RAM stays minimal!
        let settings_slot: Rc<RefCell<Option<gtk4::Window>>> = Rc::new(RefCell::new(None));
        let on_open_settings: Rc<dyn Fn()> = {
            let app_c = app.clone();
            let st_c = shared.clone();
            let slot_c = settings_slot.clone();
            Rc::new(move || {
                let existing = slot_c.borrow().clone();
                if let Some(w) = existing {
                    if w.is_visible() {
                        w.present();
                        return;
                    }
                }
                let w = settings::build_settings_window(&app_c, st_c.clone());
                let slot_d = slot_c.clone();
                w.connect_destroy(move |_| {
                    *slot_d.borrow_mut() = None;
                    state::trim_heap();
                });
                *slot_c.borrow_mut() = Some(w.clone());
                w.present();
            })
        };

        let widgets_slot: Rc<RefCell<Option<gtk4::Window>>> = Rc::new(RefCell::new(None));
        let on_open_widgets: Rc<dyn Fn()> = {
            let app_c = app.clone();
            let st_c = shared.clone();
            let slot_c = widgets_slot.clone();
            Rc::new(move || {
                let existing = slot_c.borrow().clone();
                if let Some(w) = existing {
                    if w.is_visible() {
                        w.present();
                        return;
                    }
                }
                let w = desktop::build_widgets_gallery(&app_c, st_c.clone());
                let slot_d = slot_c.clone();
                w.connect_destroy(move |_| {
                    *slot_d.borrow_mut() = None;
                    state::trim_heap();
                });
                *slot_c.borrow_mut() = Some(w.clone());
                w.present();
            })
        };

        let launcher_win = launcher::build_launcher(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            ctx_menu.clone(),
            on_open_settings.clone(),
        );
        // Keep taskbar elevated over fullscreen apps and allow typing in Quick Panel while Launcher is open!
        {
            let st_qp = shared.clone();
            let lw_qp = launcher_win.clone();
            quick_panel.connect_visibility_changed(move |open| {
                state::sync_dock_overlay(&st_qp);
                if gtk4_layer_shell::is_supported() && lw_qp.is_visible() {
                    lw_qp.set_keyboard_mode(if open {
                        KeyboardMode::OnDemand
                    } else {
                        KeyboardMode::Exclusive
                    });
                }
            });
        }
        let on_toggle_launcher: Rc<dyn Fn()> = {
            let l_win = launcher_win.clone();
            let menu_c = ctx_menu.clone();
            let qp_c = quick_panel.clone();
            let wp_c = win_preview.clone();
            let cb_c = clipboard_popup.clone();
            Rc::new(move || {
                menu_c.hide();
                wp_c.hide_now();
                cb_c.hide();
                if l_win.is_visible() {
                    qp_c.hide();
                    l_win.set_visible(false);
                } else {
                    // Instant <1ms open with live 60 FPS KWin GPU blur (ZERO frozen screenshots!)
                    l_win.present();
                }
            })
        };

        // Opens a panel from outside, e.g. for a custom keyboard shortcut in System Settings:
        //   gapplication action dev.obed.MiauShell panel "'audio'"
        {
            let act = gio::SimpleAction::new("panel", Some(glib::VariantTy::STRING));
            let qp = quick_panel.clone();
            let cb = clipboard_popup.clone();
            let tl = on_toggle_launcher.clone();
            let st_a = shared.clone();
            act.connect_activate(move |_, param| {
                let mid = st_a.borrow().screen_w as i32 / 2;
                let tab = match param.and_then(|p| p.str()) {
                    Some("launcher") => return tl(),
                    Some("clipboard") => return cb.toggle_centered(),
                    Some("audio") => quick_panel::QuickTab::Audio,
                    Some("network") => quick_panel::QuickTab::Network,
                    Some("power") => quick_panel::QuickTab::Power,
                    Some("bluetooth") => quick_panel::QuickTab::Bluetooth,
                    Some("notifications") => quick_panel::QuickTab::Notifications,
                    _ => return,
                };
                qp.toggle_at(tab, mid);
            });
            app.add_action(&act);
        }

        let desktop_win = desktop::build_desktop(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            ctx_menu.clone(),
            on_toggle_launcher.clone(),
            on_open_widgets.clone(),
            on_open_settings.clone(),
        );
        if shared.borrow().config.desktop_enabled {
            desktop_win.present();
        }

        let taskbar_win = taskbar::build_taskbar(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            shared_tray.clone(),
            ctx_menu.clone(),
            quick_panel.clone(),
            overflow_drawer.clone(),
            win_preview.clone(),
            clipboard_popup.clone(),
            notif_center.clone(),
            on_toggle_launcher.clone(),
            on_open_widgets.clone(),
            on_open_settings.clone(),
        );
        taskbar_win.present();

        // Track secondary desktop + taskbar windows lazily by connector:
        // - Never creates a redundant secondary desktop for the primary monitor
        // - Never creates hidden secondary taskbar windows when `secondary_dock.enabled == false`!
        let secondary_wins: Rc<
            RefCell<HashMap<String, (gdk::Monitor, Option<gtk4::Window>, Option<gtk4::ApplicationWindow>)>>,
        > = Rc::new(RefCell::new(HashMap::new()));
        let active_mon_ref: Rc<RefCell<Option<gdk::Monitor>>> =
            Rc::new(RefCell::new(primary_mon.clone()));
        let reconciling = Rc::new(Cell::new(false));

        let reconcile_monitors: Rc<dyn Fn()> = {
            let app_m = app.clone();
            let st_m = shared.clone();
            let tb_m = taskbar_win.clone();
            let tray_m = shared_tray.clone();
            let active_m = active_mon_ref.clone();
            let sec_map = secondary_wins.clone();
            let rec_guard = reconciling.clone();
            let menu_m = ctx_menu.clone();
            let cb_toggle = on_toggle_launcher.clone();
            let cb_widgets = on_open_widgets.clone();
            let cb_settings = on_open_settings.clone();
            Rc::new(move || {
                if rec_guard.get() {
                    return;
                }
                rec_guard.set(true);
                let Some(display) = gdk::Display::default() else {
                    rec_guard.set(false);
                    return;
                };
                let monitors = display.monitors();
                let mut valid_mons: Vec<(gdk::Monitor, String, gdk::Rectangle)> = Vec::new();
                for i in 0..monitors.n_items() {
                    if let Some(obj) = monitors.item(i) {
                        if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                            let g = mon.geometry();
                            if mon.is_valid() && g.width() > 0 && g.height() > 0 {
                                let conn = mon
                                    .connector()
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("Monitor {}", i + 1));
                                valid_mons.push((mon, conn, g));
                            }
                        }
                    }
                }
                if valid_mons.is_empty() {
                    rec_guard.set(false);
                    return;
                }

                // 1. Determine active primary monitor first so we NEVER create wasted secondary windows for it!
                let (preferred, cur_conn, cur_x, cur_y, cur_w, cur_h, sec_dock_on) = {
                    let st = st_m.borrow();
                    (
                        st.config.monitor_connector.clone(),
                        st.primary_connector.clone(),
                        st.mon_x,
                        st.mon_y,
                        st.screen_w as i32,
                        st.screen_h as i32,
                        st.config.secondary_dock.enabled,
                    )
                };

                let chosen = preferred
                    .as_deref()
                    .and_then(|pref| valid_mons.iter().find(|(_, c, _)| c == pref))
                    .or_else(|| valid_mons.iter().find(|(_, _, g)| g.x() == 0 && g.y() == 0))
                    .or_else(|| valid_mons.first())
                    .cloned();

                let Some((target_mon, target_conn, tg)) = chosen else {
                    rec_guard.set(false);
                    return;
                };

                // 2. Lazily ensure secondary desktop (and optional secondary dock) ONLY for non-primary monitors
                let mut sec_changed = false;
                for (mon, conn, _) in &valid_mons {
                    if conn == &target_conn {
                        // Hide any existing secondary windows on the monitor that just became primary
                        if let Some((_, s_desk_opt, s_dock_opt)) = sec_map.borrow().get(conn) {
                            if let Some(sd) = s_desk_opt {
                                sd.set_visible(false);
                            }
                            if let Some(sk) = s_dock_opt {
                                sk.set_visible(false);
                            }
                        }
                        continue;
                    }
                    let mut map = sec_map.borrow_mut();
                    let entry = map
                        .entry(conn.clone())
                        .or_insert_with(|| (mon.clone(), None, None));
                    if &entry.0 != mon {
                        entry.0 = mon.clone();
                        sec_changed = true;
                        if gtk4_layer_shell::is_supported() {
                            if let Some(ref sd) = entry.1 {
                                sd.set_visible(false);
                                sd.set_monitor(Some(mon));
                            }
                            if let Some(ref sk) = entry.2 {
                                sk.set_visible(false);
                                sk.set_monitor(Some(mon));
                            }
                        }
                    }
                    if entry.1.is_none() {
                        sec_changed = true;
                        entry.1 = Some(desktop::build_secondary_desktop(
                            &app_m,
                            st_m.clone(),
                            mon,
                            conn.clone(),
                            menu_m.clone(),
                            cb_settings.clone(),
                        ));
                    }
                    if sec_dock_on && entry.2.is_none() {
                        sec_changed = true;
                        entry.2 = Some(taskbar::build_secondary_taskbar(
                            &app_m,
                            st_m.clone(),
                            mon,
                            conn.clone(),
                            tray_m.clone(),
                            menu_m.clone(),
                            cb_toggle.clone(),
                            cb_widgets.clone(),
                            cb_settings.clone(),
                        ));
                    }
                }

                // Hide secondary windows belonging to disconnected monitors
                {
                    let live_conns: std::collections::HashSet<&str> =
                        valid_mons.iter().map(|(_, c, _)| c.as_str()).collect();
                    for (conn, (_, s_desk_opt, s_dock_opt)) in sec_map.borrow().iter() {
                        if !live_conns.contains(conn.as_str()) {
                            if let Some(sd) = s_desk_opt {
                                if sd.is_visible() {
                                    sec_changed = true;
                                }
                                sd.set_visible(false);
                            }
                            if let Some(sk) = s_dock_opt {
                                if sk.is_visible() {
                                    sec_changed = true;
                                }
                                sk.set_visible(false);
                            }
                        }
                    }
                }

                let mon_obj_changed = active_m.borrow().as_ref() != Some(&target_mon);
                let geom_changed = cur_conn.as_deref() != Some(target_conn.as_str())
                    || cur_x != tg.x()
                    || cur_y != tg.y()
                    || cur_w != tg.width()
                    || cur_h != tg.height();
                let dock_hidden = !tb_m.is_visible();

                if mon_obj_changed || geom_changed || dock_hidden {
                    *active_m.borrow_mut() = Some(target_mon.clone());
                    st_m.borrow_mut().apply_active_monitor_geometry(
                        tg.x(),
                        tg.y(),
                        tg.width() as u32,
                        tg.height() as u32,
                        Some(target_conn),
                    );
                    state::notify_monitor_change(&st_m, &target_mon);
                } else if sec_changed {
                    state::notify_secondary_change(&st_m);
                }
                rec_guard.set(false);
            })
        };

        // Also trigger lazy creation immediately if user enables secondary dock in Settings!
        {
            let rec_sec = reconcile_monitors.clone();
            shared.borrow_mut().on_secondary_change.push(rec_sec);
        }

        // Initial secondary windows setup + react immediately to hotplug / monitor power off & on!
        reconcile_monitors();
        if let Some(display) = gdk::Display::default() {
            let monitors = display.monitors();
            let rec_ev = reconcile_monitors.clone();
            monitors.connect_items_changed(move |_, _, _, _| {
                rec_ev();
                // Follow-up check after 350ms once KWin finishes updating wl_output geometry
                let rec_later = rec_ev.clone();
                glib::timeout_add_local_once(Duration::from_millis(350), move || {
                    rec_later();
                });
            });
        }
        // Lightweight 1.5s safety reconciliation in case DPMS/kscreen toggles a monitor without items-changed
        {
            let rec_poll = reconcile_monitors.clone();
            glib::timeout_add_local(Duration::from_millis(1500), move || {
                rec_poll();
                glib::ControlFlow::Continue
            });
        }

        // Trim startup allocations (desktop files scan, initial wallpaper decode) after first paint,
        // and gently return freed glibc pages every 60s so long-running sessions stay <80 MiB!
        glib::timeout_add_seconds_local_once(2, || {
            state::trim_heap();
        });
        glib::timeout_add_seconds_local(60, || {
            state::trim_heap();
            glib::ControlFlow::Continue
        });

        // Watch KWin GPU plugin live state (e.g. instant hot-switch after install or KWin upgrade!)
        {
            let st_kwin = shared.clone();
            glib::timeout_add_seconds_local(5, move || {
                if kwin_glass_bridge::refresh_kwin_plugin_active() {
                    kwin_glass_bridge::sync_config(&st_kwin.borrow().config);
                    state::notify_visual_change(&st_kwin);
                }
                glib::ControlFlow::Continue
            });
        }

        // Global Windows / Meta key tap + `Win + V` clipboard history listener
        let meta_listener = hotkey::MetaKeyListener::start();
        let last_meta = Rc::new(Cell::new(meta_listener.count()));
        let last_meta_fire = Rc::new(Cell::new(Instant::now() - Duration::from_secs(1)));
        let last_clip_key = Rc::new(Cell::new(meta_listener.clipboard_count()));
        let last_clip_fire = Rc::new(Cell::new(Instant::now() - Duration::from_secs(1)));

        // Sync open windows, Meta key, and Win+V into GTK UI (0 child processes, 0 polling screenshots!)
        let last_win_ver = Rc::new(Cell::new(0u64));
        let st_poll = shared.clone();
        let toggle_meta = on_toggle_launcher;
        let clip_hk = clipboard_popup;
        let menu_hk = ctx_menu;
        let qp_hk = quick_panel;
        let wp_hk = win_preview;
        let lwin_hk = launcher_win;
        glib::timeout_add_local(Duration::from_millis(60), move || {
            let mcount = meta_listener.count();
            if mcount != last_meta.get() {
                last_meta.set(mcount);
                // 220ms debounce so simultaneous evdev + KWin D-Bus events never double-toggle!
                let now = Instant::now();
                if now.duration_since(last_meta_fire.get()) >= Duration::from_millis(220) {
                    last_meta_fire.set(now);
                    toggle_meta();
                }
            }

            let ccount = meta_listener.clipboard_count();
            if ccount != last_clip_key.get() {
                last_clip_key.set(ccount);
                let now = Instant::now();
                if now.duration_since(last_clip_fire.get()) >= Duration::from_millis(220) {
                    last_clip_fire.set(now);
                    menu_hk.hide();
                    qp_hk.hide();
                    wp_hk.hide_now();
                    lwin_hk.set_visible(false);
                    clip_hk.toggle_centered();
                }
            }

            // Lock-free, zero-allocation version check (only clones Vec<OpenWindow> when windows change!)
            let cur_ver = st_poll.borrow().window_tracker.version();
            if cur_ver != last_win_ver.get() {
                let (ver, list) = st_poll.borrow().window_tracker.snapshot();
                last_win_ver.set(ver);
                st_poll.borrow_mut().open_windows = list;
                state::notify_windows_change(&st_poll);
            }
            glib::ControlFlow::Continue
        });
    });

    app.run();
}
