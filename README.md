# gpui-pre 0.3.16 with custom paint

Longbridge's [gpui-pre](https://crates.io/crates/gpui-pre) 0.3.16 is a snapshot of
Zed's GPUI at `344bcda`. This branch holds the four gpui-pre crates that the
`custom-paint` branch of this fork changes, as published on crates.io, with that
change applied on top:

| Crate | Change |
|---|---|
| `gpui-pre` | `Window::paint_custom`, the `PaintCustom` primitive and `PrimitiveBatch::Customs` |
| `gpui-pre-wgpu` | `WgpuCustomPaint`; wgpu 31.0.1 instead of gpui-pre's 30.0.1 |
| `gpui-pre-d3d11` | `D3D11CustomPaint` |
| `gpui-pre-apple` | `MetalCustomPaint` |

Every other gpui-pre crate stays on crates.io at 0.3.16. The first commit is the
four crates exactly as published; the second applies the patch, which is also
kept as `custom-paint.patch`.

## Using it

`[patch]` only applies in the root workspace, so an application adds this to
its own `Cargo.toml`:

```toml
[patch.crates-io]
gpui-pre = { git = "https://github.com/jlowry-contrib/zed", branch = "gpui-pre-0.3.16" }
gpui-pre-apple = { git = "https://github.com/jlowry-contrib/zed", branch = "gpui-pre-0.3.16" }
gpui-pre-d3d11 = { git = "https://github.com/jlowry-contrib/zed", branch = "gpui-pre-0.3.16" }
gpui-pre-wgpu = { git = "https://github.com/jlowry-contrib/zed", branch = "gpui-pre-0.3.16" }
```

Building gpui-pre 0.3.16 needs Rust 1.95 or later (`str::trim_prefix`).
