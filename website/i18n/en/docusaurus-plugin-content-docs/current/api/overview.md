---
title: API overview
---

# API overview

Use `Canvas` for immediate drawing and `RetainedScene` for transactional updates. `NativeContext` selects a device; `NativeRenderer` submits to an owned image, texture, or host render target. `TextFontSystem` and `TextContext` prepare text, while `Canvas::push_svg_with_options` lowers SVG input. Errors are returned as `NativeError`, `RetainedSceneError`, and `SvgError`.

## 3D path tracing plugins

Plugins that read the primary hit atlas should keep the default `RayPlugin::needs_primary_hits()` value of `true`. Built-in RR generates guides from path hits. Path can skip the separate visibility pass when no plugin needs the hit atlas, screen materials or split radiance and both adaptive sampling and path guiding are off. Camera and mesh pose history still supply motion vectors.
