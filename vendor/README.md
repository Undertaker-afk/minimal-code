# Vendored crates

## gpui-pre-windows 0.3.14 (Apache-2.0)

A copy of the crate from crates.io, patched in through `[patch.crates-io]` in the
root `Cargo.toml`. GPUI has no backdrop blur; this copy adds one for Windows, so
floating surfaces look like frosted glass.

### What changed

Every change is marked with `minimal-code backdrop blur`.

| File | Change |
| --- | --- |
| `src/directx_renderer/backdrop.rs` | New: the blur pipeline and the contract with the app. |
| `src/directx_renderer.rs` | Uses the pipeline; the opaque pass stops at the first blur. |
| `src/shaders.hlsl` | The blur shaders and the opaque pass limit. |
| `src/util.rs`, `src/events.rs`, `src/gpui_windows.rs` | Scroll cursor (marked `minimal-code scroll cursor`): `set_scroll_cursor` shows one of the Windows autoscroll cursors for `crates/mc-frontend/src/autoscroll.rs`. |
| `build.rs` | Compiles the new shaders. |

### Contract with the app

The app side is `crates/mc-frontend/src/backdrop.rs`. It paints a marked quad;
the full description of the mark is at the top of
`src/directx_renderer/backdrop.rs`. `BACKDROP_BLUR_MARK` there and `MARK` in the
app must be equal.

### Updating

1. Copy the new crate version from the Cargo registry over this folder.
2. Reapply the marked changes (search the old copy for `minimal-code backdrop blur`).
3. Set the version in `Cargo.lock` with `cargo update -p gpui-pre-windows`.
4. Start the app in dark and light and check the input field over the dots and
   over chat text.

### Other platforms

macOS and Linux use their own GPUI renderers, which ignore the marked quad. The
app gives floating surfaces a denser tint there (`backdrop::SUPPORTED`). Real
blur needs the same pass in that platform's renderer; then add the platform to
`SUPPORTED`.

## G2 corners: gpui-pre-windows, gpui-pre-wgpu, gpui-pre-apple 0.3.14 (Apache-2.0)

All rounded quads (backgrounds, borders, shadows, clipped images) get
curvature-continuous (G2) corners, like Figma's corner smoothing 0.6 and Apple's
continuous corners. Every change is marked with `minimal-code G2 corners`.

| File | Change |
| --- | --- |
| `gpui-pre-windows/src/shaders.hlsl` | Windows (DirectX). |
| `gpui-pre-wgpu/src/shaders.wgsl` | Linux and other wgpu targets. |
| `gpui-pre-apple/src/shaders.metal` | macOS (Metal). |

How it works: `g2_extent` lets the corner curve start 1.6 times the radius from
the corner (capped at half the quad's shorter side); `g2_exponent` picks the
superellipse exponent that keeps the circle's diagonal point, so a corner looks
as large as before. `quad_sdf_impl` measures the corner with that superellipse
norm instead of a circle. Pills and circles (radius = half the side) stay
exact circles (exponent 2). Borders of equal width follow the same curve; the
rare unequal-width border still uses GPUI's elliptic inner edge.

Checked: the HLSL compiles in the Windows build; the WGSL validates with naga
30.0.2 in all three combinations the renderer builds (storage, WebGL, subpixel).
The Metal file is not compiled on Windows; build on a Mac before release.

### Updating

Copy the new crate version over the folder, then reapply the marked changes
(search the old copy for `minimal-code G2 corners`).
