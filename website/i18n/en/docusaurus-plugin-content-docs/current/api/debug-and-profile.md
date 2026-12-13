---
title: Debug and incremental statistics
---

# Debug and incremental statistics

`NativeRenderer::set_profile_capacity(n)` keeps the last n successful frames in
chronological order. Read `frame_profiles().back()` for the latest `FrameProfile`.
Zero releases the samples and disables timing by default. Each sample pairs CPU
materialization, preparation, encoding and submission durations with the frame's
`IncrementalRenderStats`. Reusing a completed frame records zero submissions and
zero encoding and submission times. Capture never requests a GPU wait or readback.

`set_scroll_reuse(true)` opts into moving renderer-owned history on uniform,
integer physical translations of unchanged retained solid rectangles, circles,
lines and candles. Fixed siblings, clips, text, effects, lost history and forced
redraw use ordinary damage handling. `stats.scroll_reuse` reports both origins and
the physical extent. Compare `changed_tiles` before reuse with the final `dirty_tiles`.

`NativeRenderer::incremental_render_config` and `incremental_render_stats` describe retained redraw decisions. Use `set_incremental_render_config` to tune the policy, and `invalidate_retained_history` when external state makes output history invalid. Run release-mode tests serially and use API validation when diagnosing device or shader faults.
