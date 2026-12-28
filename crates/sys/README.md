# sys

`sys` holds the plain system calls and pure helpers that a plugin links for
itself, without the desktop's libraries: `paths` (`VPath` to `Path` and
back, `file://` URIs), `fs` (the bulk directory reader, the native copy,
links, mode bits, allocated sizes, the names a file system refuses),
`process` (a helper without a console window, the job in a terminal's
foreground, the command that runs a script in a terminal), `sevenzip` (the 7-Zip library bound at run time, for the disk
images `ImageFormat` names), `heif` (`libheif` bound at run time, for the
HEIC photos), `agent` (the SSH agent's socket) and
`command_block` (the block of the `rick` command in Rick's shell files).
What belongs to the desktop, such as the trash or the keychain, a plugin
asks of the host instead (`ext::Host`). It is the part of the OS layer
without a desktop, so like `platform` it may hold `unsafe` and
`cfg(target_os)`. It depends on `types` and `runtime`; `platform`
re-exports its modules for the kernel, and the `ext-*` crates depend on it
directly.
