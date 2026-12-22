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
    void renderPassQuad(KWin::GLFramebuffer *dstFbo, KWin::GLShader *shader, KWin::GLTexture *srcTex, float offset);
    void renderGlassRect(const KWin::RenderTarget &renderTarget,
                         const KWin::RenderViewport &viewport,
                         KWin::EffectWindow *w,
                         const MiauGlassShm &snap,
                         const MiauGlassRect &rect,
                         const KWin::Region &deviceRegion);

    int m_shmFd = -1;
    const volatile MiauGlassShm *m_shm = nullptr;
    MiauGlassShm m_frameSnap{};
    bool m_frameSnapValid = false;
    uint64_t m_drawnRectsCount = 0;
    // Glass painted in the previous frame of each view, to erase it when a panel moves or closes
    std::unordered_map<KWin::RenderView *, KWin::Region> m_paintedGlass;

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
