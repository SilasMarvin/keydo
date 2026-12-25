# keydo_lean

This experimental Keydo plugin:

- Shows Lean goals at the cursor
- Marks lines still being checked
- Restarts a file after changing imports, on request

Add `LspPlugin::new()` and `LeanPlugin::new()` to your editor. The bundled
configuration starts `lake serve` for `.lean` files. Make sure `lake` is on
the server’s `PATH`. The example editor binds `Space l g` to toggle goals.

For abbreviations such as `\alpha`, add `keydo_unicode_input` separately.
