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
gpui-pre = { git = "ssh://git@github.com/jlowry-contrib/zed.git", branch = "gpui-pre-0.3.16" }
gpui-pre-apple = { git = "ssh://git@github.com/jlowry-contrib/zed.git", branch = "gpui-pre-0.3.16" }
gpui-pre-d3d11 = { git = "ssh://git@github.com/jlowry-contrib/zed.git", branch = "gpui-pre-0.3.16" }
gpui-pre-wgpu = { git = "ssh://git@github.com/jlowry-contrib/zed.git", branch = "gpui-pre-0.3.16" }
```

gpui-pre 0.3.16 uses `str::trim_prefix`, which Rust 1.94 lacks; 1.100.1 is tested.

## Checking it

```sh
cargo check --workspace
# The published Cargo.toml drops the dev features the tests need; add them back:
cargo test -p gpui-pre-apple --features "test-support,bench-support,objc2-core-video/CVPixelBuffer,objc2-core-video/CVBase"
```

## Moving to a new gpui-pre release

When a gpui-pre release names a new `zed-rev` (in each crate's
`[package.metadata.gpui-pre]`), rebase `custom-paint` onto that commit, then
rebuild this branch: replace the four crates with the new release as published
(first commit), apply `custom-paint`'s changes to `src/` and to
`gpui-pre-apple/vendor/gpui/src/`, take `gpui-pre-wgpu/src` from `custom-paint`
as it is (it reverts gpui-pre's wgpu-30 adaptations), and set wgpu to 31.0.1 in
`gpui-pre-wgpu/Cargo.toml`. Regenerate `custom-paint.patch` with
`git diff <first commit> HEAD -- . ':!custom-paint.patch'`.
