# Native editor redesign

The Windows editor uses GPUI for its single application window and wgpu for
the map. The Phoenix IDE reference informs the centered opening form and the
resizable inspector; Patch Builder informs the integrated title bar, recessed
path controls and restrained gold accents. Dots belong to the opening background,
never to the scene. The workspace has no permanent left column.

| Role | Dark | Light |
| --- | --- | --- |
| Background | `#282828` | `#EAE9E6` |
| Panel | `#222222` | `#F9F9F8` |
| Recess | `#171717` | `#FFFFFF` |
| Divider | `#383838` | `#D4D3CF` |
| Accent | `#EBC785` | `#855908` |
| Primary text | `#E8E8E8` | `#24231F` |
| Supporting text | `#A3A3A3` | `#615F5A` |
| Hover | `#333333` | `#E9E8E4` |
| Persistent selection | `#414141` | `#DCDAD5` |
| Success | `#78D69B` | `#13683E` |
| Error | `#F28B82` | `#B52521` |

Inter is used for controls and headings, JetBrains Mono for paths, masks and
telemetry. Both fonts and the vector icon paths are embedded. NSWE arrows
indicate open directions and bars indicate blocked ones. Scene colors and
direction bits do not depend on the UI theme.

The map occupies the flexible space beside Inspector, Visualização and Projeto.
Its child surface uses physical pixels, with a cutout for GPUI popups. Camera
projection and picking use the same dimensions. Losing focus cancels relative
input. Project choices are drafts until the replacement is ready. Saving targets
the active document; the saved revision is independent of its restore base.

Project decoding, collision buffers, initial overlays and textured resources are
prepared in `src/editor_view/loading.rs` on a worker thread. The current scene
remains visible until the replacement is ready. `src/editor_view/overlays.rs`
owns the 16×16-block chunk cache: local changes reuse unaffected buffers, global
filters regenerate all chunks, and hidden NSWE glyphs are rebuilt lazily.

Visual batches preserve material blend/depth state, authored alpha cutoffs and
separate opacity inputs. Opaque/masked geometry is drawn before transparent
surfaces, which retain per-surface batches for back-to-front sorting. Encountered
pipeline variants and shared bitmap uploads are prepared on the same worker.
BSP visual visibility is independent of collision passability; invisible faces
and zone/sky portals are not rendered as ordinary textured polygons.

Texture uploads share a 16 MiB staging admission budget, accounting for padded
rows across every mip level. An oversized individual upload runs alone; a final
fence completes all pending uploads before publishing the scene.
Rebased batch bounds support conservative view-frustum rejection. Visible draw
order is cached until the camera/projection changes, preserving opaque-first and
back-to-front transparent order without rebuilding geometry or allocating per
frame. Adjacent draws reuse unchanged pipeline/material bindings.

Check both themes with short and long paths, an empty session, a loading
project, an error, a textured map and a multi-floor selection. At each display
scale, check that resizing, moving and restoring the window preserves picking,
and that menus and dialogs block input to the underlying map.
