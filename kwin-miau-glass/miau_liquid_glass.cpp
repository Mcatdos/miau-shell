#include "miau_liquid_glass.h"
#include "miau_shaders_gen.h"

#include <kwin/core/rendertarget.h>
#include <kwin/core/renderviewport.h>
#include <kwin/opengl/glshadermanager.h>
#include <kwin/opengl/glvertexbuffer.h>
#include <kwin/window.h>

#include <QDebug>
#include <QMatrix4x4>
#include <QVector2D>
#include <epoxy/gl.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

using namespace KWin;

static constexpr float kPi = 3.14159265358979323846f;

MiauLiquidGlassEffect::MiauLiquidGlassEffect()
{
    ensureShmMapped();
    connect(effects, &EffectsHandler::windowDeleted, this, [this](EffectWindow *w) {
        m_glassItems.erase(w);
        markAllDirty();
    });
    // The shell animates its own panels. Glide, Scale or Fade would paint them into an empty offscreen
    // buffer while they open, and the glass, which samples what is behind, would come out black.
    connect(effects, &EffectsHandler::windowAdded, this, &MiauLiquidGlassEffect::claimAnimations);
    for (EffectWindow *w : effects->stackingOrder()) {
        claimAnimations(w);
    }
    connect(effects, &EffectsHandler::viewRemoved, this, [this](RenderView *view) {
        effects->makeOpenGLContextCurrent(); // its textures go with it
        m_view = nullptr;
        m_views.erase(view);
    });
    connect(effects, &EffectsHandler::windowAdded, this, &MiauLiquidGlassEffect::trackWindow);
    for (EffectWindow *w : effects->stackingOrder()) {
        trackWindow(w);
    }
    connect(effects, &EffectsHandler::windowClosed, this, &MiauLiquidGlassEffect::markAllDirty);
    connect(effects, &EffectsHandler::stackingOrderChanged, this, &MiauLiquidGlassEffect::markAllDirty);
    connect(effects, &EffectsHandler::desktopChanged, this, &MiauLiquidGlassEffect::markAllDirty);
}

MiauLiquidGlassEffect::~MiauLiquidGlassEffect()
{
    effects->makeOpenGLContextCurrent();
    m_view = nullptr;
    m_views.clear();
    if (m_shm && m_shm != MAP_FAILED) {
        munmap(const_cast<MiauGlassShm *>(m_shm), sizeof(MiauGlassShm));
        m_shm = nullptr;
    }
    if (m_shmFd >= 0) {
        close(m_shmFd);
        m_shmFd = -1;
    }
}

bool MiauLiquidGlassEffect::supported()
{
    return effects && effects->isOpenGLCompositing();
}

bool MiauLiquidGlassEffect::ensureShmMapped()
{
    if (m_shm && m_shm != MAP_FAILED) {
        return true;
    }
    int fd = shm_open(MIAU_GLASS_SHM_NAME, O_RDONLY, 0);
    if (fd < 0) {
        return false;
    }
    // Reading past the end of a short mapping raises SIGBUS, which would take the compositor down
    struct stat st = {};
    if (fstat(fd, &st) != 0 || st.st_uid != getuid() || st.st_size < off_t(sizeof(MiauGlassShm))) {
        close(fd);
        return false;
    }
    void *ptr = mmap(nullptr, sizeof(MiauGlassShm), PROT_READ, MAP_SHARED, fd, 0);
    if (ptr == MAP_FAILED) {
        close(fd);
        return false;
    }
    m_shmFd = fd;
    m_shm = reinterpret_cast<const volatile MiauGlassShm *>(ptr);
    return true;
}

// `out` keeps the previous frame's snapshot when the writer is busy, so glass never blinks off.
bool MiauLiquidGlassEffect::readSnapshot(MiauGlassShm &out) const
{
    if (!m_shm || m_shm == MAP_FAILED) {
        return false;
    }
    for (int attempt = 0; attempt < 4; ++attempt) {
        uint32_t s1 = __atomic_load_n(&m_shm->seq, __ATOMIC_ACQUIRE);
        if (s1 & 1u) {
            continue;
        }
        MiauGlassShm tmp;
        std::memcpy(&tmp, const_cast<const MiauGlassShm *>(m_shm), sizeof(MiauGlassShm));
        __atomic_thread_fence(__ATOMIC_ACQUIRE);
        uint32_t s2 = __atomic_load_n(&m_shm->seq, __ATOMIC_RELAXED);
        if (s1 == s2) {
            out = tmp;
            break;
        }
    }
    return out.magic == MIAU_GLASS_MAGIC && out.version == MIAU_GLASS_VERSION
        && out.enabled != 0 && out.owner_pid > 0 && out.rect_count > 0;
}

void MiauLiquidGlassEffect::trackWindow(EffectWindow *w)
{
    markAllDirty();
    connect(w, &EffectWindow::windowDamaged, this, [this](EffectWindow *w) {
        markDirty(w, RectF(w->expandedGeometry()));
        // The content of a live window has just been replaced by the one drawn at its new place
        MiauGlassShm snap{};
        if (m_shm && w->pid() == m_frameSnap.owner_pid && readSnapshot(snap)) {
            const uint32_t wid = identifyWindow(w, snap);
            for (const MiauLiveWindow &live : snap.live) {
                if (live.win_id != MIAU_WIN_NONE && live.win_id == wid) {
                    m_landed[wid] = live.gen;
                }
            }
        }
    });
    connect(w, &EffectWindow::windowFrameGeometryChanged, this, [this](EffectWindow *w, const RectF &old) {
        markDirty(w, old);
        markDirty(w, RectF(w->expandedGeometry()));
    });
    connect(w, &EffectWindow::windowOpacityChanged, this, &MiauLiquidGlassEffect::markAllDirty);
    connect(w, &EffectWindow::minimizedChanged, this, &MiauLiquidGlassEffect::markAllDirty);
}

void MiauLiquidGlassEffect::markDirty(const EffectWindow *w, const RectF &area)
{
    for (auto &[view, state] : m_views) {
        if (state.allDirty) {
            continue;
        }
        if (state.dirty.size() >= 64) {
            state.allDirty = true;
            state.dirty.clear();
        } else {
            state.dirty.emplace_back(w, area);
        }
    }
}

void MiauLiquidGlassEffect::markAllDirty()
{
    for (auto &[view, state] : m_views) {
        state.allDirty = true;
        state.dirty.clear();
    }
}

// Rectangle of a window that is being moved by the effect, and where its content is drawn.
const MiauGlassRect *MiauLiquidGlassEffect::liveRect(uint32_t winId, float &baseX, float &baseY) const
{
    if (!m_frameSnapValid || winId == MIAU_WIN_NONE) {
        return nullptr;
    }
    for (const MiauLiveWindow &live : m_frameSnap.live) {
        if (live.win_id != winId) {
            continue;
        }
        const auto landed = m_landed.find(winId);
        const bool atNext = landed != m_landed.end() && landed->second == live.gen;
        baseX = atNext ? live.next_x : live.base_x;
        baseY = atNext ? live.next_y : live.base_y;
        const uint32_t count = std::min<uint32_t>(m_frameSnap.rect_count, MIAU_MAX_RECTS);
        for (uint32_t i = 0; i < count; ++i) {
            if (m_frameSnap.rects[i].win_id == winId) {
                return &m_frameSnap.rects[i];
            }
        }
    }
    return nullptr;
}

static uint64_t glassKey(const EffectWindow *w, uint32_t index)
{
    return (uint64_t(reinterpret_cast<uintptr_t>(w)) << 8) ^ index;
}

void MiauLiquidGlassEffect::claimAnimations(EffectWindow *w)
{
    MiauGlassShm snap{};
    if (!w || !ensureShmMapped() || !readSnapshot(snap) || w->pid() != snap.owner_pid) {
        return;
    }
    const Window *kw = w->window();
    if (w->isDock() || (kw && (kw->layer() == OverlayLayer || kw->layer() == BelowLayer))) {
        const QVariant self = QVariant::fromValue(static_cast<void *>(this));
        w->setData(WindowAddedGrabRole, self);
        w->setData(WindowClosedGrabRole, self);
    }
}

static QVector3D unpackColor(float packed, const QVector3D &fallback)
{
    if (!(packed >= 1.0f && packed <= 16777216.0f)) {
        return fallback;
    }
    const uint32_t rgb = uint32_t(packed) - 1u;
    return QVector3D(((rgb >> 16) & 255u) / 255.0f, ((rgb >> 8) & 255u) / 255.0f, (rgb & 255u) / 255.0f);
}

// Area sampled by renderGlassRect(), in global logical coordinates: scaled, rotated, plus margin.
static RectF sampledBounds(const EffectWindow *w, const MiauGlassRect &gr)
{
    const RectF fg = w->frameGeometry();
    const double rw = gr.w > 0.5f ? gr.w : fg.width();
    const double rh = gr.h > 0.5f ? gr.h : fg.height();
    const double rx = gr.w > 0.5f ? (fg.x() + gr.x) : fg.x();
    const double ry = gr.h > 0.5f ? (fg.y() + gr.y) : fg.y();
    const double sx = std::clamp(gr.scale_x > 0.05f ? double(gr.scale_x) : 1.0, 0.5, 1.5);
    const double sy = std::clamp(gr.scale_y > 0.05f ? double(gr.scale_y) : 1.0, 0.5, 1.5);
    const double rot = gr.rot_deg * (double(kPi) / 180.0);
    const double ca = std::abs(std::cos(rot));
    const double sa = std::abs(std::sin(rot));
    const double bw = (rw * sx * ca + rh * sy * sa) * 0.5 + 36.0;
    const double bh = (rw * sx * sa + rh * sy * ca) * 0.5 + 36.0;
    return RectF(rx + rw * 0.5 - bw, ry + rh * 0.5 - bh, 2.0 * bw, 2.0 * bh);
}

uint32_t MiauLiquidGlassEffect::identifyWindow(EffectWindow *w, const MiauGlassShm &snap) const
{
    if (!w || w->pid() != snap.owner_pid || w->isDeleted() || !w->isVisible()) {
        return MIAU_WIN_NONE;
    }
    if (w->isDesktop()) {
        return MIAU_WIN_NONE; // Wallpaper layer sits underneath miau-widgets
    }
    if (w->isDock()) {
        return MIAU_WIN_DOCK;
    }

    // Check explicit caption/class/role first (works for any xdg_toplevel or named surface)
    const QString tag = (w->windowClass() + QLatin1Char(' ') + w->windowRole() + QLatin1Char(' ') + w->caption()).toLower();
    if (tag.contains(QLatin1String("miau-launcher")) || tag.contains(QLatin1String("miaushell apps"))) {
        return MIAU_WIN_LAUNCHER;
    }
    if (tag.contains(QLatin1String("miau-quick-panel")) || tag.contains(QLatin1String("quick panel"))) {
        return MIAU_WIN_QUICK_PANEL;
    }
    if (tag.contains(QLatin1String("miau-clipboard")) || tag.contains(QLatin1String("portapapeles"))) {
        return MIAU_WIN_CLIPBOARD;
    }
    if (tag.contains(QLatin1String("miau-overflow")) || tag.contains(QLatin1String("overflow"))) {
        return MIAU_WIN_OVERFLOW;
    }
    if (tag.contains(QLatin1String("miau-shell-menu")) || tag.contains(QLatin1String("miaushell menu"))) {
        return MIAU_WIN_CONTEXT_MENU;
    }
    if (tag.contains(QLatin1String("miau-window-preview")) || tag.contains(QLatin1String("window preview"))) {
        return MIAU_WIN_PREVIEW;
    }
    if (tag.contains(QLatin1String("miau-notification")) || tag.contains(QLatin1String("notification"))) {
        return MIAU_WIN_NOTIFICATION;
    }
    if (tag.contains(QLatin1String("miau-widgets")) || tag.contains(QLatin1String("miaushell widgets"))) {
        return MIAU_WIN_WIDGETS;
    }

    // Wayland wlr-layer-shell windows in KWin 6 have empty class/role/caption:
    // identify them deterministically via Layer + geometry + stacking order!
    Window *kw = w->window();
    if (!kw) {
        return MIAU_WIN_NONE;
    }
    const Layer layer = kw->layer();
    if (layer == DesktopLayer) {
        return MIAU_WIN_NONE;
    }
    if (layer == BelowLayer) {
        return MIAU_WIN_WIDGETS;
    }
    // Every popup of miau-shell uses Layer::Overlay. The window type says nothing here: KWin reports
    // any layer-shell namespace it does not know ("miau-launcher"...) as a normal window. The other
    // layers are Settings, the Widgets Gallery and tooltips, which have no glass.
    if (layer != OverlayLayer) {
        return MIAU_WIN_NONE;
    }

    const RectF fg = w->frameGeometry();
    const bool isFullscreenOverlay = (fg.width() >= 800.0 && fg.height() >= 420.0);
    if (!isFullscreenOverlay) {
        // Compact anchored popups: top-right notification toast vs bottom dock window preview
        const double screenY = w->screen() ? w->screen()->geometry().y() : 0.0;
        return (fg.y() - screenY < 120.0) ? MIAU_WIN_NOTIFICATION : MIAU_WIN_PREVIEW;
    }

    // Fullscreen overlays (Launcher, QuickPanel, Clipboard, Overflow, ContextMenu):
    // match the k-th visible fullscreen miau-shell overlay in KWin's stacking order
    // against the k-th active fullscreen overlay win_id in SHM (ordered bottom-to-top)!
    static constexpr uint32_t kOverlayOrder[] = {
        MIAU_WIN_LAUNCHER,
        MIAU_WIN_QUICK_PANEL,
        MIAU_WIN_CLIPBOARD,
        MIAU_WIN_OVERFLOW,
        MIAU_WIN_CONTEXT_MENU,
    };
    const uint32_t count = std::min<uint32_t>(snap.rect_count, MIAU_MAX_RECTS);
    uint32_t activeOverlays[5] = {};
    int activeN = 0;
    for (uint32_t cand : kOverlayOrder) {
        for (uint32_t i = 0; i < count; ++i) {
            if (snap.rects[i].win_id == cand && snap.rects[i].alpha > 0.01f) {
                activeOverlays[activeN++] = cand;
                break;
            }
        }
    }
    if (activeN == 0) {
        return MIAU_WIN_NONE;
    }
    if (activeN == 1) {
        return activeOverlays[0];
    }

    int myIdx = 0;
    const auto stack = effects->stackingOrder();
    for (EffectWindow *other : stack) {
        if (other == w) {
            break;
        }
        if (!other || other->pid() != snap.owner_pid || other->isDeleted() || !other->isVisible()) {
            continue;
        }
        if (other->isDesktop() || other->isDock()) {
            continue;
        }
        Window *okw = other->window();
        if (!okw || okw->layer() != OverlayLayer) {
            continue;
        }
        const RectF ofg = other->frameGeometry();
        if (ofg.width() >= 800.0 && ofg.height() >= 420.0) {
            ++myIdx;
        }
    }
    return activeOverlays[std::min(myIdx, activeN - 1)];
}

QString MiauLiquidGlassEffect::debug(const QString &) const
{
    QString out;
    out += QStringLiteral("caps=live\n"); // read by the shell
    out += QStringLiteral("shm_mapped=%1 valid=%2 shaders_ok=%3 shaders_failed=%4 drawn=%5\n")
               .arg(m_shm != nullptr)
               .arg(m_frameSnapValid)
               .arg(m_glassShader != nullptr)
               .arg(m_shadersFailed)
               .arg(m_drawnRectsCount);
    if (m_frameSnapValid) {
        out += QStringLiteral("owner_pid=%1 enabled=%2 engine=%3 dark=%4 rects=%5\n")
                   .arg(m_frameSnap.owner_pid)
                   .arg(m_frameSnap.enabled)
                   .arg(m_frameSnap.engine)
                   .arg(m_frameSnap.dark)
                   .arg(m_frameSnap.rect_count);
        for (EffectWindow *w : effects->stackingOrder()) {
            if (w && w->pid() == m_frameSnap.owner_pid && w->isVisible()) {
                Window *kw = w->window();
                const RectF fg = w->frameGeometry();
                out += QStringLiteral("  win layer=%1 dock=%2 desk=%3 geom=(%4,%5 %6x%7) id=%8\n")
                           .arg(kw ? int(kw->layer()) : -1)
                           .arg(w->isDock())
                           .arg(w->isDesktop())
                           .arg(int(fg.x()))
                           .arg(int(fg.y()))
                           .arg(int(fg.width()))
                           .arg(int(fg.height()))
                           .arg(identifyWindow(w, m_frameSnap));
            }
        }
    }
    return out;
}

bool MiauLiquidGlassEffect::isActive() const
{
    return true;
}

void MiauLiquidGlassEffect::prePaintScreen(ScreenPrePaintData &data)
{
    ensureShmMapped();
    m_frameSnapValid = readSnapshot(m_frameSnap);
    ViewState &view = m_views[data.view];
    m_view = &view;
    view.fresh.clear();
    view.redrawn.clear();
    view.grounds.clear();
    for (const auto &[who, where] : view.dirty) {
        view.redrawn.insert(who);
    }
    std::unordered_map<uint64_t, Rect> glass; // every glass on screen
    Region repaint; // the ones to make again, with what is behind
    std::unordered_set<uint64_t> present;
    if (m_frameSnapValid) {
        // A glass samples the frame being painted, so to make it again everything behind it must be
        // repainted in this frame too. It cannot depend on `data.paint`: KWin collects the damage of
        // the windows after this call.
        const auto windows = effects->stackingOrder();
        const uint32_t count = std::min<uint32_t>(m_frameSnap.rect_count, MIAU_MAX_RECTS);
        std::unordered_set<const EffectWindow *> below;
        for (EffectWindow *w : windows) {
            const uint32_t wid = identifyWindow(w, m_frameSnap);
            if (wid != MIAU_WIN_NONE) {
                float bx, by;
                const bool live = liveRect(wid, bx, by) != nullptr;
                for (uint32_t i = 0; i < count; ++i) {
                    const auto &gr = m_frameSnap.rects[i];
                    if (gr.win_id != wid || gr.alpha <= 0.01f) {
                        continue;
                    }
                    const uint64_t key = glassKey(w, i);
                    const Rect area = sampledBounds(w, gr).toAlignedRect();
                    present.insert(key);
                    glass.emplace(key, area);
                    const auto cached = view.cache.find(key);
                    bool stale = live || view.allDirty || cached == view.cache.end() || !cached->second.valid
                        || cached->second.configGen != m_frameSnap.config_gen
                        || std::memcmp(&cached->second.rect, &gr, sizeof gr) != 0;
                    for (const auto &[who, where] : view.dirty) {
                        stale = stale || (below.contains(who) && where.intersects(RectF(area)));
                    }
                    if (stale) {
                        repaint |= area;
                        view.fresh.insert(key);
                    }
                }
            }
            below.insert(w);
        }
    }
    std::erase_if(view.cache, [&](const auto &entry) {
        return !present.contains(entry.first);
    });
    // A glass that changes or goes away leaves its old place to be repainted: the damage of the window
    // does not cover the glass drawn around its content
    for (const auto &[key, area] : view.painted) {
        if (!glass.contains(key) || view.fresh.contains(key)) {
            repaint |= area;
        }
    }
    data.paint |= repaint;
    view.painted = std::move(glass);
    view.dirty.clear();
    view.allDirty = false;

    effects->prePaintScreen(data);
}

void MiauLiquidGlassEffect::postPaintScreen()
{
    // Not while painting: this adds and removes scene items
    updateBackgroundItems();
    // A live window is moved from the shared memory, without commits that would cause a new frame
    if (m_frameSnapValid) {
        for (const MiauLiveWindow &live : m_frameSnap.live) {
            float bx, by;
            if (const MiauGlassRect *gr = liveRect(live.win_id, bx, by)) {
                for (EffectWindow *w : effects->stackingOrder()) {
                    if (identifyWindow(w, m_frameSnap) == live.win_id) {
                        effects->addRepaint(sampledBounds(w, *gr).toAlignedRect());
                    }
                }
            }
        }
    }
    effects->postPaintScreen();
}

void MiauLiquidGlassEffect::updateBackgroundItems()
{
    std::unordered_map<EffectWindow *, RectF> wanted;
    if (m_frameSnapValid) {
        const uint32_t count = std::min<uint32_t>(m_frameSnap.rect_count, MIAU_MAX_RECTS);
        for (EffectWindow *w : effects->stackingOrder()) {
            const uint32_t wid = identifyWindow(w, m_frameSnap);
            if (wid == MIAU_WIN_NONE || !w->windowItem()) {
                continue;
            }
            for (uint32_t i = 0; i < count; ++i) {
                const auto &gr = m_frameSnap.rects[i];
                if (gr.win_id == wid && gr.alpha > 0.01f) {
                    const RectF local = sampledBounds(w, gr).translated(-w->pos());
                    RectF &bounds = wanted[w];
                    bounds = bounds.isEmpty() ? local : bounds.united(local);
                }
            }
        }
    }
    std::erase_if(m_glassItems, [&](const auto &entry) {
        return !wanted.contains(entry.first);
    });
    for (const auto &[w, bounds] : wanted) {
        GlassItem &glass = m_glassItems[w];
        if (!glass.item) {
            glass.item = std::make_unique<BackgroundEffectItem>(w->windowItem());
            glass.item->setPixelsToExpandRepaintsBelowOpaqueRegions(36);
        }
        if (glass.bounds != bounds) {
            glass.bounds = bounds;
            glass.item->setEffectBoundingRect(bounds);
        }
    }
}

void MiauLiquidGlassEffect::prePaintWindow(RenderView *view, EffectWindow *w, WindowPrePaintData &data)
{
    if (m_frameSnapValid && identifyWindow(w, m_frameSnap) != MIAU_WIN_NONE) {
        data.setTranslucent();
        float bx, by;
        if (liveRect(identifyWindow(w, m_frameSnap), bx, by)) {
            data.setTransformed();
        }
    }
    effects->prePaintWindow(view, w, data);
}

bool MiauLiquidGlassEffect::ensureShaders()
{
    if (m_glassShader && m_downShader && m_upShader) {
        return true;
    }
    if (m_shadersFailed) {
        return false;
    }
    const QByteArray hdr = epoxy_is_desktop_gl()
        ? QByteArrayLiteral("#version 140\n")
        : QByteArrayLiteral("#version 300 es\nprecision highp float;\n");

    const QByteArray vert = hdr + QByteArray::fromRawData(kQuadVertSrc, std::strlen(kQuadVertSrc));
    m_downShader = ShaderManager::instance()->loadShaderFromCode(
        vert, hdr + QByteArray::fromRawData(kKawaseDownFragSrc, std::strlen(kKawaseDownFragSrc)));
    m_upShader = ShaderManager::instance()->loadShaderFromCode(
        vert, hdr + QByteArray::fromRawData(kKawaseUpFragSrc, std::strlen(kKawaseUpFragSrc)));
    m_glassShader = ShaderManager::instance()->loadShaderFromCode(
        vert, hdr + QByteArray::fromRawData(kLiquidGlassFragSrc, std::strlen(kLiquidGlassFragSrc)));

    if (!m_downShader || !m_upShader || !m_glassShader) {
        qWarning() << "[MiauLiquidGlass] Failed to compile one or more GLSL shaders!";
        m_shadersFailed = true;
        return false;
    }
    return true;
}

bool MiauLiquidGlassEffect::ensureBuffers(int w, int h)
{
    w = std::clamp(w, 8, 4096);
    h = std::clamp(h, 8, 4096);
    if (m_sharpTex && m_bufW >= w && m_bufH >= h) {
        return true;
    }
    // One size for every glass, as big as the biggest one: each uses the corner it needs. They used to be
    // stretched over it, and the blur, which is measured in pixels of the buffer, changed with its size
    const int allocW = std::max(m_bufW, (w + 63) & ~63);
    const int allocH = std::max(m_bufH, (h + 63) & ~63);
    const int hw = std::max(4, allocW / 2);
    const int hh = std::max(4, allocH / 2);
    const int qw = std::max(2, allocW / 4);
    const int qh = std::max(2, allocH / 4);

    auto makePair = [](int tw, int th, std::unique_ptr<GLTexture> &tex, std::unique_ptr<GLFramebuffer> &fbo) -> bool {
        fbo.reset();
        tex = GLTexture::allocate(GL_RGBA8, QSize(tw, th));
        if (!tex) {
            return false;
        }
        tex->setFilter(GL_LINEAR);
        tex->setWrapMode(GL_CLAMP_TO_EDGE);
        fbo = std::make_unique<GLFramebuffer>(tex.get());
        return fbo && fbo->valid();
    };

    if (!makePair(allocW, allocH, m_sharpTex, m_sharpFbo) ||
        !makePair(hw, hh, m_down1Tex, m_down1Fbo) ||
        !makePair(qw, qh, m_down2Tex, m_down2Fbo) ||
        !makePair(hw, hh, m_up1Tex, m_up1Fbo)) {
        m_bufW = m_bufH = 0;
        return false;
    }
    m_bufW = allocW;
    m_bufH = allocH;
    return true;
}

// The part in use of every buffer is its lower left corner, as OpenGL counts: `dst` and `src`.
void MiauLiquidGlassEffect::renderPassQuad(GLFramebuffer *dstFbo, const QSize &dst, GLShader *shader, GLTexture *srcTex, const QSize &src, float offset)
{
    GLFramebuffer::pushFramebuffer(dstFbo);
    glViewport(0, 0, dst.width(), dst.height());
    const float u = float(src.width()) / float(srcTex->width());
    const float v = float(src.height()) / float(srcTex->height());

    QMatrix4x4 mvp;
    mvp.ortho(0.0f, float(dst.width()), float(dst.height()), 0.0f, -1.0f, 1.0f);

    ShaderBinder binder(shader);
    shader->setUniform("modelViewProjectionMatrix", mvp);
    shader->setUniform("tex", 0);
    shader->setUniform("halfpixel", QVector2D(0.5f / float(srcTex->width()), 0.5f / float(srcTex->height())));
    shader->setUniform("offset", offset);
    shader->setUniform("uvMax", QVector2D(u, v));

    glActiveTexture(GL_TEXTURE0);
    srcTex->bind();

    const float w = float(dst.width());
    const float h = float(dst.height());
    const std::array<GLVertex2D, 6> verts = {{
        {{0.0f, 0.0f}, {0.0f, v}},
        {{w,    0.0f}, {u, v}},
        {{0.0f, h   }, {0.0f, 0.0f}},
        {{w,    0.0f}, {u, v}},
        {{w,    h   }, {u, 0.0f}},
        {{0.0f, h   }, {0.0f, 0.0f}},
    }};

    GLVertexBuffer *vbo = GLVertexBuffer::streamingBuffer();
    vbo->reset();
    vbo->setVertices(verts);
    vbo->render(GL_TRIANGLES);

    srcTex->unbind();
    GLFramebuffer::popFramebuffer();
}

// Two triangles per rectangle, in device pixels, with the texture spread over `area`.
static QList<GLVertex2D> quads(const QList<RectF> &rects, const Rect &area, double dpr)
{
    QList<GLVertex2D> verts;
    verts.reserve(rects.size() * 6);
    for (const RectF &r : rects) {
        const auto vertex = [&](double x, double y) {
            return GLVertex2D{
                .position = QVector2D(float(x * dpr), float(y * dpr)),
                .texcoord = QVector2D(float((x - area.left()) / area.width()),
                                      float(1.0 - (y - area.top()) / area.height())),
            };
        };
        verts << vertex(r.left(), r.top()) << vertex(r.right(), r.top()) << vertex(r.left(), r.bottom())
              << vertex(r.right(), r.top()) << vertex(r.right(), r.bottom()) << vertex(r.left(), r.bottom());
    }
    return verts;
}

static bool ensureCache(GlassCache &cache, const QSize &size)
{
    if (cache.tex && cache.tex->size() == size) {
        return true;
    }
    cache.valid = false;
    cache.fbo.reset();
    cache.tex = GLTexture::allocate(GL_RGBA8, size);
    if (!cache.tex) {
        return false;
    }
    cache.tex->setFilter(GL_LINEAR);
    cache.tex->setWrapMode(GL_CLAMP_TO_EDGE);
    cache.fbo = std::make_unique<GLFramebuffer>(cache.tex.get());
    return cache.fbo->valid();
}

void MiauLiquidGlassEffect::drawCached(const RenderViewport &viewport, const GlassCache &cache, const Rect &area, const QList<RectF> &clips)
{
    const GLboolean blend = glIsEnabled(GL_BLEND);
    glEnable(GL_BLEND);
    glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
    ShaderBinder binder(ShaderTrait::MapTexture);
    binder.shader()->setUniform(GLShader::Mat4Uniform::ModelViewProjectionMatrix, viewport.projectionMatrix());
    glActiveTexture(GL_TEXTURE0);
    cache.tex->bind();
    GLVertexBuffer *vbo = GLVertexBuffer::streamingBuffer();
    vbo->reset();
    vbo->setVertices(quads(clips, area, viewport.scale()));
    vbo->render(GL_TRIANGLES);
    cache.tex->unbind();
    if (!blend) {
        glDisable(GL_BLEND);
    }
}

void MiauLiquidGlassEffect::renderGlassRect(const RenderTarget &renderTarget,
                                            const RenderViewport &viewport,
                                            EffectWindow *w,
                                            const MiauGlassShm &snap,
                                            const MiauGlassRect &gr,
                                            const Region &deviceRegion,
                                            uint64_t key,
                                            const QPointF &moved)
{
    if (!ensureShaders()) {
        return;
    }

    const RectF fg = w->frameGeometry();
    const float rw = gr.w > 0.5f ? gr.w : float(fg.width());
    const float rh = gr.h > 0.5f ? gr.h : float(fg.height());
    if (rw < 4.0f || rh < 4.0f) {
        return;
    }
    const float rx = float(fg.x() + moved.x()) + (gr.w > 0.5f ? gr.x : 0.0f);
    const float ry = float(fg.y() + moved.y()) + (gr.h > 0.5f ? gr.y : 0.0f);
    const float sx = std::clamp(gr.scale_x > 0.05f ? gr.scale_x : 1.0f, 0.5f, 1.5f);
    const float sy = std::clamp(gr.scale_y > 0.05f ? gr.scale_y : 1.0f, 0.5f, 1.5f);
    const float rotRad = gr.rot_deg * (kPi / 180.0f);

    const float cx = rx + rw * 0.5f;
    const float cy = ry + rh * 0.5f;
    const float ca = std::abs(std::cos(rotRad));
    const float sa = std::abs(std::sin(rotRad));
    const float bw = (rw * 0.5f * sx) * ca + (rh * 0.5f * sy) * sa;
    const float bh = (rw * 0.5f * sx) * sa + (rh * 0.5f * sy) * ca;

    const float pad = 34.0f;
    const Rect outLogical = viewport.renderRect().toAlignedRect();
    // On a grid that belongs to the screen: the blur shrinks the picture by 4, and if its corners moved
    // with the panel, what stays still behind would tremble
    const auto down = [](float v) { return int(std::floor(v / 4.0f)) * 4; };
    const auto up = [](float v) { return int(std::ceil(v / 4.0f)) * 4; };
    const int capX = down(cx - bw - pad), capY = down(cy - bh - pad);
    const Rect rawCap(capX, capY, up(cx + bw + pad) - capX, up(cy + bh + pad) - capY);
    const Rect capLogical = rawCap.intersected(outLogical);
    if (capLogical.width() < 4 || capLogical.height() < 4) {
        return;
    }

    // Only paint where KWin repaints this window afterwards: glass drawn anywhere else would stay on
    // top of content (icons, text) that is not going to be drawn again in this frame.
    QList<RectF> clips;
    if (deviceRegion == Region::infinite()) {
        clips.append(RectF(capLogical));
    } else {
        for (const Rect &deviceRect : deviceRegion.rects()) {
            const RectF clip = viewport.mapFromDeviceCoordinates(RectF(deviceRect)).intersected(RectF(capLogical));
            if (!clip.isEmpty()) {
                clips.append(clip);
            }
        }
    }
    if (clips.isEmpty()) {
        return;
    }

    const double dpr = viewport.scale();
    float unusedX, unusedY;
    const bool live = !moved.isNull() || liveRect(gr.win_id, unusedX, unusedY) != nullptr;

    // Making the glass needs its whole background painted in this frame. When KWin repaints only a
    // piece (an icon of the taskbar), what is behind did not change and the finished glass is reused.
    const Rect panel = viewport.mapToDeviceCoordinatesAligned(RectF(rx, ry, rw, rh)) & viewport.deviceRect();
    // The same when the repaint covers it all just because the panel itself drew something: GTK marks
    // the whole window as changed when it draws on the CPU.
    const bool complete = !moved.isNull() || deviceRegion == Region::infinite() || (m_view && m_view->fresh.contains(key))
        || (deviceRegion.contains(panel) && !(m_view && m_view->redrawn.contains(w)));
    GlassCache scratch;
    GlassCache &cache = m_view ? m_view->cache[key] : scratch;
    if (!complete && cache.valid && cache.area == capLogical) {
        drawCached(viewport, cache, capLogical, clips);
        return;
    }

    const int capDevW = std::max(4, int(std::round(capLogical.width() * dpr)));
    const int capDevH = std::max(4, int(std::round(capLogical.height() * dpr)));
    if (!ensureBuffers(capDevW, capDevH)) {
        return;
    }

    // Save GL state we touch
    GLboolean prevBlend = glIsEnabled(GL_BLEND);
    GLboolean prevScissor = glIsEnabled(GL_SCISSOR_TEST);
    GLint prevViewport[4] = {0, 0, 0, 0};
    glGetIntegerv(GL_VIEWPORT, prevViewport);

    glDisable(GL_SCISSOR_TEST);
    glDisable(GL_BLEND);

    // 1. Capture what is behind, pixel by pixel, into the lower left corner of the buffer. More than 4096
    //    does not fit: that is made smaller
    const QSize full(std::min(capDevW, m_bufW), std::min(capDevH, m_bufH));
    if (!m_sharpFbo->blitFromRenderTarget(renderTarget, viewport, capLogical,
                                          Rect(0, m_bufH - full.height(), full.width(), full.height()))) {
        if (auto *rtFbo = renderTarget.framebuffer()) {
            glBindFramebuffer(GL_FRAMEBUFFER, rtFbo->handle());
        }
        glViewport(prevViewport[0], prevViewport[1], prevViewport[2], prevViewport[3]);
        if (prevScissor) glEnable(GL_SCISSOR_TEST);
        if (prevBlend) glEnable(GL_BLEND);
        return;
    }

    // 2. Determine blur strength for active engine
    const uint32_t sidx = std::min<uint32_t>(gr.surface_idx, 4);
    const MiauSurfaceParams &sp = snap.surfaces[sidx];
    float blurPx = 0.0f;
    if (snap.engine == 1 && sp.use_liquid != 0) {
        blurPx = std::clamp(snap.yoshuke.blur_radius, 0.0f, 32.0f);
    } else if (sp.use_liquid != 0) {
        blurPx = sp.frost < 0.04f ? 0.0f : std::clamp((2.0f + sp.frost * 26.0f) * (0.75f + 0.25f * snap.intensity), 0.0f, 32.0f);
    } else {
        blurPx = 14.0f;
    }

    const auto shrunk = [&full](int by) {
        return QSize(std::max(1, (full.width() + by - 1) / by), std::max(1, (full.height() + by - 1) / by));
    };
    GLTexture *blurOutTex = m_sharpTex.get();
    QSize blurOut = full;
    if (blurPx >= 1.0f) {
        const float off1 = std::clamp(blurPx * 0.14f, 0.5f, 3.2f);
        const float off2 = std::clamp(blurPx * 0.22f, 0.7f, 4.5f);
        const QSize half = shrunk(2), quarter = shrunk(4);
        renderPassQuad(m_down1Fbo.get(), half, m_downShader.get(), m_sharpTex.get(), full, off1);
        renderPassQuad(m_down2Fbo.get(), quarter, m_downShader.get(), m_down1Tex.get(), half, off2);
        renderPassQuad(m_up1Fbo.get(), half, m_upShader.get(), m_down2Tex.get(), quarter, off2);
        blurOutTex = m_up1Tex.get();
        blurOut = half;
    }

    // 3. Make the glass: straight onto the screen if it is moving, or into its cache if it will stay
    const auto backToScreen = [&] {
        if (auto *rtFbo = renderTarget.framebuffer()) {
            glBindFramebuffer(GL_FRAMEBUFFER, rtFbo->handle());
        }
        glViewport(prevViewport[0], prevViewport[1], prevViewport[2], prevViewport[3]);
        glEnable(GL_BLEND);
        glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
    };
    const bool useCache = !live && ensureCache(cache, QSize(capDevW, capDevH));
    QMatrix4x4 projection = viewport.projectionMatrix();
    if (useCache) {
        glBindFramebuffer(GL_FRAMEBUFFER, cache.fbo->handle());
        glViewport(0, 0, capDevW, capDevH);
        glDisable(GL_BLEND);
        glClearColor(0, 0, 0, 0);
        glClear(GL_COLOR_BUFFER_BIT); // the shader discards what is outside the panel
        projection = QMatrix4x4();
        projection.ortho(capLogical.left() * dpr, capLogical.right() * dpr,
                         capLogical.bottom() * dpr, capLogical.top() * dpr, -1.0f, 1.0f);
    } else {
        cache.valid = false;
        backToScreen();
    }

    const float radius = (gr.radius < 0.0f) ? (rh * 0.5f) : std::clamp(gr.radius, 0.0f, std::min(rw, rh) * 0.5f);

    ShaderBinder binder(m_glassShader.get());
    GLShader *sh = m_glassShader.get();
    sh->setUniform("modelViewProjectionMatrix", projection);
    sh->setUniform("u_scale_first", int(live));
    sh->setUniform("u_sharp", 0);
    sh->setUniform("u_blur", 1);
    const auto used = [](const QSize &part, const GLTexture *tex) {
        return QVector2D(float(part.width()) / float(tex->width()), float(part.height()) / float(tex->height()));
    };
    sh->setUniform("u_sharp_max", used(full, m_sharpTex.get()));
    sh->setUniform("u_blur_max", used(blurOut, blurOutTex));

    sh->setUniform("u_cap_size", QVector2D(float(capLogical.width()), float(capLogical.height())));
    sh->setUniform("u_center", QVector2D(cx - float(capLogical.x()), cy - float(capLogical.y())));
    sh->setUniform("u_half_size", QVector2D(rw * 0.5f, rh * 0.5f));
    sh->setUniform("u_radius", radius);
    sh->setUniform("u_scale", QVector2D(sx, sy));
    sh->setUniform("u_rot_rad", rotRad);
    sh->setUniform("u_alpha", std::clamp(gr.alpha, 0.0f, 1.0f));

    sh->setUniform("u_engine", int(snap.engine));
    sh->setUniform("u_use_liquid", int(sp.use_liquid));
    sh->setUniform("u_dark", int(snap.dark));
    sh->setUniform("u_passthrough", snap.passthrough_alpha);
    sh->setUniform("u_glass_color", unpackColor(sp.glass_color, snap.dark ? QVector3D(0.075f, 0.095f, 0.145f) : QVector3D(0.95f, 0.96f, 0.98f)));
    sh->setUniform("u_edge_color", unpackColor(sp.edge_color, QVector3D(1.0f, 1.0f, 1.0f)));

    // MiauLiquidGlass uniforms
    sh->setUniform("u_bevel", sp.bevel);
    sh->setUniform("u_profile", sp.profile);
    sh->setUniform("u_thickness", sp.thickness);
    sh->setUniform("u_rim", sp.rim);
    sh->setUniform("u_refraction", sp.refraction);
    sh->setUniform("u_frost", blurPx < 1.0f ? 0.0f : sp.frost);
    sh->setUniform("u_rim_clear", sp.rim_clear);
    sh->setUniform("u_chroma", sp.chroma);
    sh->setUniform("u_specular", sp.specular);
    sh->setUniform("u_shade", sp.shade);
    sh->setUniform("u_saturation", sp.saturation);
    sh->setUniform("u_tint", sp.tint);
    sh->setUniform("u_ior", sp.ior);

    // Liquid Glass de yoshuke123 uniforms
    const MiauYoshukeParams &yp = snap.yoshuke;
    sh->setUniform("u_y_max_z", yp.max_z);
    sh->setUniform("u_y_disp_scale", yp.displacement_scale);
    sh->setUniform("u_y_profile_n", yp.profile_shape_n);
    sh->setUniform("u_y_ior", yp.ior);
    sh->setUniform("u_y_chroma", yp.chroma_strength);
    sh->setUniform("u_y_corner_smooth", yp.corner_smoothing);
    sh->setUniform("u_y_rim_width", yp.rim_width);
    sh->setUniform("u_y_rim_intensity", yp.rim_intensity);
    sh->setUniform("u_y_rim_dir_pow", yp.rim_directional_power);
    sh->setUniform("u_y_rim_pow", yp.rim_power);
    sh->setUniform("u_y_specular", yp.specular_intensity);
    sh->setUniform("u_y_shininess", yp.shininess);
    sh->setUniform("u_y_sheen", yp.sheen_intensity);
    sh->setUniform("u_y_light_deg", yp.light_angle_deg);
    sh->setUniform("u_y_ao_intensity", yp.ao_intensity);
    sh->setUniform("u_y_ao_radius", yp.ao_radius);
    sh->setUniform("u_y_tint_strength", yp.tint_strength);
    sh->setUniform("u_y_blur_mix", blurPx < 1.0f ? 0.0f : std::clamp(blurPx / 6.0f, 0.25f, 1.0f));
    sh->setUniform("u_y_oklab_hl", int(yp.highlight_backdrop_color));
    sh->setUniform("u_y_lens_flip", int(yp.lens_flip));

    glActiveTexture(GL_TEXTURE0);
    m_sharpTex->bind();
    glActiveTexture(GL_TEXTURE1);
    blurOutTex->bind();

    // viewport.projectionMatrix() maps scaled logical coordinates (logical * scale) to renderTarget NDC,
    // handling multi-monitor offsets and output transforms automatically.
    const QList<GLVertex2D> verts = quads(useCache ? QList<RectF>{RectF(capLogical)} : clips, capLogical, dpr);

    GLVertexBuffer *vbo = GLVertexBuffer::streamingBuffer();
    vbo->reset();
    vbo->setVertices(verts);
    vbo->render(GL_TRIANGLES);
    ++m_drawnRectsCount;

    glActiveTexture(GL_TEXTURE1);
    blurOutTex->unbind();
    glActiveTexture(GL_TEXTURE0);
    m_sharpTex->unbind();

    if (useCache) {
        backToScreen();
        cache.area = capLogical;
        cache.rect = gr;
        cache.configGen = snap.config_gen;
        cache.valid = true;
        drawCached(viewport, cache, capLogical, clips);
    }

    if (prevScissor) glEnable(GL_SCISSOR_TEST);
    if (!prevBlend) glDisable(GL_BLEND);
}

bool MiauLiquidGlassEffect::drawWindow(const RenderTarget &renderTarget,
                                       const RenderViewport &viewport,
                                       EffectWindow *w,
                                       int mask,
                                       const Region &deviceRegion,
                                       WindowPaintData &data)
{
    if (!m_frameSnapValid) {
        return effects->drawWindow(renderTarget, viewport, w, mask, deviceRegion, data);
    }
    const uint32_t wid = identifyWindow(w, m_frameSnap);
    if (m_view && w->isDesktop() && w->pid() == m_frameSnap.owner_pid) {
        m_view->grounds.push_back({w->frameGeometry(), QPointF(data.xTranslation(), data.yTranslation()), deviceRegion});
    }
    if (m_view && wid == MIAU_WIN_WIDGETS && data.xTranslation() == 0.0 && data.yTranslation() == 0.0) {
        // The widgets are on every desktop, and KWin leaves them still while it slides the rest. They belong
        // to the wallpaper: one copy goes with each of its own
        const auto mine = [w](const Ground &ground) {
            return ground.window == w->frameGeometry();
        };
        const bool sliding = std::ranges::any_of(m_view->grounds, [&mine](const Ground &ground) {
            return mine(ground) && !ground.moved.isNull();
        });
        if (sliding) {
            bool done = true;
            for (const Ground &ground : m_view->grounds) {
                if (mine(ground) && !ground.region.isEmpty()) {
                    WindowPaintData copy(data);
                    copy.translate(ground.moved.x(), ground.moved.y());
                    done = drawPanel(renderTarget, viewport, w, wid, mask, ground.region, copy) && done;
                }
            }
            return done;
        }
    }
    return drawPanel(renderTarget, viewport, w, wid, mask, deviceRegion, data);
}

// A window with the glass of its panels under it.
bool MiauLiquidGlassEffect::drawPanel(const RenderTarget &renderTarget,
                                      const RenderViewport &viewport,
                                      EffectWindow *w,
                                      uint32_t wid,
                                      int mask,
                                      const Region &deviceRegion,
                                      WindowPaintData &data)
{
    if (wid != MIAU_WIN_NONE) {
        const QPointF moved(data.xTranslation(), data.yTranslation());
        const uint32_t count = std::min<uint32_t>(m_frameSnap.rect_count, MIAU_MAX_RECTS);
        for (uint32_t i = 0; i < count; ++i) {
            const auto &gr = m_frameSnap.rects[i];
            if (gr.win_id == wid && gr.alpha > 0.01f) {
                renderGlassRect(renderTarget, viewport, w, m_frameSnap, gr, deviceRegion, glassKey(w, i), moved);
            }
        }
    }
    // Moved here, over what the window drew the last time: the shell does not redraw anything.
    // Panel center goes from `base` to its live place; the shader applies the same order.
    float bx, by;
    if (const MiauGlassRect *gr = liveRect(wid, bx, by)) {
        const QPointF from(bx + gr->w * 0.5, by + gr->h * 0.5);
        const QPointF to(gr->x + gr->w * 0.5, gr->y + gr->h * 0.5);
        data.setXScale(data.xScale() * gr->scale_x);
        data.setYScale(data.yScale() * gr->scale_y);
        data.setRotationAxis(Qt::ZAxis);
        data.setRotationAngle(gr->rot_deg);
        data.setRotationOrigin(QVector3D(from.x(), from.y(), 0.0));
        data.translate(to.x() - from.x() * gr->scale_x, to.y() - from.y() * gr->scale_y);
    }
    return effects->drawWindow(renderTarget, viewport, w, mask, deviceRegion, data);
}

class MiauLiquidGlassFactory : public KWin::EffectPluginFactory
{
    Q_OBJECT
    Q_PLUGIN_METADATA(IID EffectPluginFactory_iid FILE "metadata.json")
    Q_INTERFACES(KPluginFactory)

public:
    explicit MiauLiquidGlassFactory() = default;
    ~MiauLiquidGlassFactory() override = default;

    bool isSupported() const override { return MiauLiquidGlassEffect::supported(); }
    bool enabledByDefault() const override { return true; }
    KWin::Effect *createEffect() const override { return new MiauLiquidGlassEffect(); }
};

#include "miau_liquid_glass.moc"
