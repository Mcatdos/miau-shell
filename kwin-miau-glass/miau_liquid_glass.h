#pragma once

#include "miau_glass_shm.h"

#include <kwin/effect/effect.h>
#include <kwin/effect/effecthandler.h>
#include <kwin/effect/effectwindow.h>
#include <kwin/opengl/glframebuffer.h>
#include <kwin/opengl/glshader.h>
#include <kwin/opengl/gltexture.h>

#include <memory>

class MiauLiquidGlassEffect : public KWin::Effect
{
    Q_OBJECT

public:
    MiauLiquidGlassEffect();
    ~MiauLiquidGlassEffect() override;

    static bool supported();

    void prePaintScreen(KWin::ScreenPrePaintData &data) override;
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
    bool ensureShaders();
    bool ensureBuffers(int w, int h);
    void renderPassQuad(KWin::GLFramebuffer *dstFbo, KWin::GLShader *shader, KWin::GLTexture *srcTex, float offset);
    void renderGlassRect(const KWin::RenderTarget &renderTarget,
                         const KWin::RenderViewport &viewport,
                         KWin::EffectWindow *w,
                         const MiauGlassShm &snap,
                         const MiauGlassRect &rect);

    int m_shmFd = -1;
    const volatile MiauGlassShm *m_shm = nullptr;
    MiauGlassShm m_frameSnap{};
    bool m_frameSnapValid = false;
    uint64_t m_drawnRectsCount = 0;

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
