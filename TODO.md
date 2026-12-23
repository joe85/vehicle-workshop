# TODO

## GTA V shared vehicle textures

- [ ] Let users optionally select a folder of exported GTA V texture dictionaries (`.ytd`). Support Enhanced and Legacy files. Keep Workshop usable without the library.
- [ ] Use the same texture lookup for previews and conversion. Resolve each sampler independently, starting with the vehicle’s own textures, then its parent dictionaries from `vehicles.meta` (`txdRelationships`), then shared dictionaries such as `vehshare.ytd`. Use existing fallbacks only when lookup fails.
- [ ] Handle missing or cyclic parent relationships. Prefer the active patched dictionary over older copies and report which dictionary or fallback supplied each texture.
- [ ] Embed only the shared textures the vehicle uses. Verify that local textures still win when names overlap.

### FK8 regression check

For `fk8_gta5`, follow the `FK8` → `vehicles_btype_interior` relationship and check whether the parent or shared dictionaries actually supply `black`. Preserve the local `#31` specular map either way. Compare the preview and in-game trim with and without the library.
