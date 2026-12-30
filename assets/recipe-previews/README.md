# Starter previews

MaterialCraft contributors generated these images from the original procedural
graphs saved as [editable starter projects](../sbs/starters). Each PNG has
the same stem as its source `.mcraft` file. The MaterialCraft CPU evaluator cooks the graphs at
128 pixels across. The [thumbnail studio](../../crates/ui-egui/src/template_preview/studio.rs)
shades the material maps on transparent spheres. Texture generators and
filters with procedural sources show their output directly. The light
card shows a wide panorama.

The catalog has 20 bundled previews. The 15 materials use the studio. The
remaining images show the lighting panorama, Convolution, Loop, Grid and Noise.
The longest edge of a bundled PNG is 96 pixels. Home and New Graph load these
small previews from memory without opening a project or writing to the
preview cache. The other 10 entries use icons for the empty graph, scan
processing and operations that require source images.

## Regenerating the images

Run the preview tests from the repository root after changing a graph or
adjusting the studio lighting. In PowerShell, set the output directory for
the duration of the two tests.

```powershell
$previous = $env:MC_SNAPSHOT_DIR
try {
    $env:MC_SNAPSHOT_DIR = (Resolve-Path 'assets/recipe-previews').Path
    cargo test --locked -p materialcraft-ui-egui --lib -- material_recipe_thumbnails_have_material_contrast starter_pictures_match_their_map_or_surface --test-threads=1
} finally {
    $env:MC_SNAPSHOT_DIR = $previous
}
```

Inspect the generated PNGs at card size and rerun
`cargo test --locked -p materialcraft-ui-egui --lib bundled_cards_are_ready_during_foreground_cooks`
to check the newly embedded previews.
