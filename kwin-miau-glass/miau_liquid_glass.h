#pragma once

#include "miau_glass_shm.h"

#include <kwin/effect/effect.h>
#include <kwin/effect/effecthandler.h>
#include <kwin/effect/effectwindow.h>
#include <kwin/opengl/glframebuffer.h>
#include <kwin/opengl/glshader.h>
#include <kwin/opengl/gltexture.h>

#include <kwin/scene/backgroundeffectitem.h>

#include <memory>
#include <unordered_map>
#include <unordered_set>
#include <vector>

// Finished glass, reused while neither the panel nor what is behind changes
struct GlassCache
{
    std::unique_ptr<KWin::GLTexture> tex;
    std::unique_ptr<KWin::GLFramebuffer> fbo;
    KWin::Rect area;
    MiauGlassRect rect{};
    uint32_t configGen = 0;
    bool valid = false;
};

class MiauLiquidGlassEffect : public KWin::Effect
{
    Q_OBJECT

public:
    MiauLiquidGlassEffect();
    ~MiauLiquidGlassEffect() override;

    static bool supported();

    void prePaintScreen(KWin::ScreenPrePaintData &data) override;
    void postPaintScreen() override;
    void prePaintWindow(KWin::RenderView *view, KWin::EffectWindow *w, KWin::WindowPrePaintData &data) override;
    bool drawWindow(const KWin::RenderTarget &renderTarget,
                    const KWin::RenderViewport &viewport,
                    KWin::EffectWindow *w,
                    int mask,
                    const KWin::Region &deviceRegion,
                    KWin::WindowPaintData &data) override;

    bool isActive() const override;
    QString debug(const QString &parameter) const override;
    int requestedEffectChainPosition() const override { return 75; }
    bool blocksDirectScanout() const override { return false; }

private:
    bool ensureShmMapped();
    bool readSnapshot(MiauGlassShm &out) const;
    uint32_t identifyWindow(KWin::EffectWindow *w, const MiauGlassShm &snap) const;
    void updateBackgroundItems();
    void claimAnimations(KWin::EffectWindow *w);
    bool ensureShaders();
    bool ensureBuffers(int w, int h);
    void renderPassQuad(KWin::GLFramebuffer *dstFbo, const QSize &dst, KWin::GLShader *shader, KWin::GLTexture *srcTex, const QSize &src, float offset);
    void renderGlassRect(const KWin::RenderTarget &renderTarget,
                         const KWin::RenderViewport &viewport,
                         KWin::EffectWindow *w,
                         const MiauGlassShm &snap,
                         const MiauGlassRect &rect,
                         const KWin::Region &deviceRegion,
                         uint64_t key,
                         const QPointF &moved);
    bool drawPanel(const KWin::RenderTarget &renderTarget,
                   const KWin::RenderViewport &viewport,
                   KWin::EffectWindow *w,
                   uint32_t wid,
                   int mask,
                   const KWin::Region &deviceRegion,
                   KWin::WindowPaintData &data);
    void drawCached(const KWin::RenderViewport &viewport, const GlassCache &cache, const KWin::Rect &area, const QList<KWin::RectF> &clips);
    void trackWindow(KWin::EffectWindow *w);
    void markDirty(const KWin::EffectWindow *w, const KWin::RectF &area);
    void markAllDirty();
    const MiauGlassRect *liveRect(uint32_t winId, float &baseX, float &baseY) const;

    int m_shmFd = -1;
    const volatile MiauGlassShm *m_shm = nullptr;
    MiauGlassShm m_frameSnap{};
    bool m_frameSnapValid = false;
    uint64_t m_drawnRectsCount = 0;

    struct Ground
    {
        KWin::RectF window;
        QPointF moved;
        KWin::Region region;
    };

    struct ViewState
    {
        // Where each glass was in the previous frame, to erase it when a panel moves or closes
        std::unordered_map<uint64_t, KWin::Rect> painted;
        // What changed since then, with the window it belongs to: only windows below a glass matter
        std::vector<std::pair<const KWin::EffectWindow *, KWin::RectF>> dirty;
        bool allDirty = true;
        // Windows with new content of their own in this frame
        std::unordered_set<const KWin::EffectWindow *> redrawn;
        // Glasses whose background is repainted in full in this frame
        std::unordered_set<uint64_t> fresh;
        // Per view: a panel near the edge between two monitors is cut differently in each one
        std::unordered_map<uint64_t, GlassCache> cache;
        // Each copy of the wallpaper drawn in this frame, one per desktop while KWin slides them
        std::vector<Ground> grounds;
    };
    std::unordered_map<KWin::RenderView *, ViewState> m_views;
    ViewState *m_view = nullptr;

    // Last `gen` of each live window whose new content has arrived
    std::unordered_map<uint32_t, uint32_t> m_landed;

    // Tells KWin that a window samples what is behind it. Without it the wallpaper or a video may be
    // sent to its own hardware layer, and the glass would capture a black hole.
    struct GlassItem
    {
        std::unique_ptr<KWin::BackgroundEffectItem> item;
        KWin::RectF bounds;
    };
    std::unordered_map<KWin::EffectWindow *, GlassItem> m_glassItems;

    std::unique_ptr<KWin::GLShader> m_downShader;
    std::unique_ptr<KWin::GLShader> m_upShader;
    std::unique_ptr<KWin::GLShader> m_glassShader;
    bool m_shadersFailed = false;

    int m_bufW = 0;
    int m_bufH = 0;
    std::unique_ptr<KWin::GLTexture> m_sharpTex;
    std::unique_ptr<KWin::GLFramebuffer> m_sharpFbo;
    std::unique_ptr<KWin::GLTexture> m_down1Tex;
    std::unique_ptr<KWin::GLFramebuffer> m_down1Fbo;
    std::unique_ptr<KWin::GLTexture> m_down2Tex;
    std::unique_ptr<KWin::GLFramebuffer> m_down2Fbo;
    std::unique_ptr<KWin::GLTexture> m_up1Tex;
    std::unique_ptr<KWin::GLFramebuffer> m_up1Fbo;
};
