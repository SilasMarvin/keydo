1. standardize plugin names
2. Make it so when no --server is passed, if a keydo server is running in the current directory or above the current directory then it defaults to that server
3. Add live grep plugin -- this is probably different than keydo_finder but maybe they can use the same preview system?
4. Use the reader and writer methods for reading and saving files that helix uses / support utf16, etc...
5. Unify everything as config not settings -- and figure out where configs should all live syntax/... is a mess
6. Remove the search_dirs option for ThemeSettings
7. Put the loader's gramamr compilation behind a FF and avoid including all dependencies for it for keydo itself
8. Overhaul KDC cli command formats they shouldn't have to run: `keydo run ...`
9. Upgrade to ratatui 30
10. Finalize on accessors for context is it all methods for everything? What should window snapshot actually be called, etc...
11. Some friendly display for mode???
