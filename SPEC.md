# Some Thoughts

There are 3 components:
1. A keydo instance which holds onto buffers, takes in an action and produces a new state
2. A keydo server which spawns the instance, reads from the client, and updates the client with new state
3. A client which attaches to a server, reads actions from the user, sends it to the server and outputs the new state

The instance takes a command for a buffer - ONE BUFFER -- it does not support multi-buffer commands? Maybe there is an all option?

The end goal is that a keydo instance can run on the web, in a gui, wherever! Basically it is a state machine:

f(action, current_state) -> new_state

action can be one of:
1. Open File
2. Close File
3. Write File
3. Shutdown
4. User Input (Key + Modifiers / Keys? + Modifiers?, MouseEvents, ResizeEvents)

The server is just a bridge to the instance that starts a background running process

For each buffer the server tracks:
1. buffer state
2. user state (mode, location, etc...)

Everything should be pluggable! Plugins are wasm components that implement some trait

# Plugins

Plugins have their own init functions where they can register other plugins (they take in the KeydoBuilder) and they can subscribe to events.

Event is an enum including things like Opening and Closing buffers and keydo_server_common ClientEvents

Plugin event handlers should be able to:
1. Write and modify transactions
2. Execute transactions
3. Spawn widgets

This means the context they have access to needs to include:
1. open buffers
2. open windows??
3. the current transaction
4. the list of registered plugins?
5. the list of event handlers?
