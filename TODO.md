1. Add a picker plugin / widget that can be reused everywhere
2. Update command Ext builder to have methods that take in ExecutionContext and auto add origin and server
3. Add live grep plugin -- this is probably different than keydo_finder but maybe they can use the same preview system?
4. Fix janky movement when typing causes the screen to move to the right -- the cursor lags one character behind where it should be
5. Clearly define keydo invariants that are required to be followed by AI Agents -- what does a good change in keydo's repo look like -- what does a bad change look like
6. Rename WindowSnapshot window_id -> id
7. Get rid of server_id() helper on ExecutionContext and just have server().id
8. Make `window_ops` => `window` for ExecutionContext ane make sure WindowOps has a `snapshot` mehod
