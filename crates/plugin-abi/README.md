# plugin-abi

`plugin-abi` is the C interface between Rick and its plugins
(specs/plugin-boundary.md): the structures both sides read, the calls by
name with their arguments, and the wrappers through which the host
(`plugins-native`) and a plugin (`plugin-sdk`) use them without a pointer in
sight. Each side of a plugin has its own copy of this crate, built by its own
compiler, so what it says must not depend on either. `protocol.txt` lists
everything the interface ever promised; a test compares it with the code, and
a new entry needs a new protocol. The crate may depend on `types`, `ext` and
`sys`, and is one of the few that use `unsafe`, each block with a
`// SAFETY:` comment.

## Adding something

1. Raise `PROTOCOL` in `src/contract.rs` by one, unless the last one has not
   been released.
2. Add the field at the end of its structure, or the argument, call, record
   key or variant to its table, with that protocol in front. Nothing that is
   there changes, and nothing goes.
3. Say what a side without it does: a field reads as zero, an argument is
   *optional*, and one that changes what the call means carries
   `must()`, so an older side refuses the call.
4. Write the section of the list:
   `RICK_WRITE_PROTOCOL=1 cargo test -p plugin-abi --test protocol`.
