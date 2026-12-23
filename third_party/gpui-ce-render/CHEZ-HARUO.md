# This copy

`gpui_ce_render` 0.3.0, the shaders of gpui-ce with Hydra's patches
(github.com/hydralauncher/gpui-ce, commit 7600477), under its own licence
(`LICENSE-APACHE`). Chez Haruo's patches, marked "Chez Haruo patch":

- `src/shaders/common.rs`, `rounded_rectangle_signed_distance_from_corner`: a
  round corner is two pixel steps, as in the 8-bit logo.
- `src/shaders/quads.rs`, `inner_border_signed_distance`: the same steps
  inside a border, also when its sides differ, so a thick bottom border makes
  a key's side.
