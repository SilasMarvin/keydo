# Yazi keymap snippets

`KEYDO_YAZI_CONTEXT=picker` is set by the Keydo file explorer when it launches Yazi.

```toml
# Keydo "open in new pane" (Ctrl+v)
[[mgr.prepend_keymap]]
on   = "<C-v>"
run  = [
  # Only quit Yazi when it's the Keydo picker.
  '''shell --orphan -- bash -lc '
if [ "$KEYDO_YAZI_CONTEXT" = "picker" ]; then
  ya emit quit
  zellij run -- \
    kdc run \
      --server "$KEYDO_SERVER_ID" \
      %h
else
  ya emit open
fi
' '''
]
desc = "Keydo picker: open in new pane + exit; otherwise default open"

# Keydo "open in current pane"
[[mgr.prepend_keymap]]
on  = "<Enter>"
run = [
  '''shell --orphan -- bash -lc '
if [ "$KEYDO_YAZI_CONTEXT" = "picker" ]; then
  kdc action \
    --server "$KEYDO_SERVER_ID" \
    --window "$KEYDO_WINDOW_ID" \
    --command "keydo_core_actions.open_file %h"
  ya emit quit
else
  ya emit open
fi
' '''
]
desc = "Keydo picker: open in Keydo + exit; otherwise default Enter"
```
