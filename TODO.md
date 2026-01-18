1. standardize plugin names
2. Make it so when no --server is passed, if a keydo server is running in the current directory or above the current directory then it defaults to that server
3. Add live grep plugin -- this is probably different than keydo_finder but maybe they can use the same preview system?
4. Use the reader and writer methods for reading and saving files that helix uses / support utf16, etc...
5. Unify everything as config not settings -- and figure out where configs should all live syntax/... is a mess
6. Remove the search_dirs option for ThemeSettings
7. Put the loader's gramamr compilation behind a FF and avoid including all dependencies for it for keydo itself
8. Overhaul KDC cli command formats they shouldn't have to run: `keydo run ...`

# For the command pallete explorer:
1. The left list should be a table
2. We should only show plugin actions I think
3. The window id that parent window id that gets forwarded when we run an action like open finder is referring to the temporary window id that we just closed so when it issues its command back to that window id it dies.
