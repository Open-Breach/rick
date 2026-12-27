# ext-preview-mail

`ext-preview-mail` previews saved e-mail messages (EML): the subject, the
sender, the recipients and the date on top, then the text, then a list of the
attachments with name, type and size. A message in HTML shows as an HTML file
does, through the reader of `ext-preview-markup`, with the pictures the
message holds; the *Rendered* toggle leads to the source and *Copy* gives
that. Nothing outside the file is read, neither on the disk nor on the web, so
pictures that report that a message was opened do not, and no script runs. The
address stands beside the name of a person, a signed or an encrypted message
says so without anything being checked or decrypted, and what is read of a
message is bounded. It is a plugin of its own: a release publishes it as a
separate package, and `rick` links it only behind the opt-in `preview-mail`
feature. It ships behind the C interface (specs/plugin-boundary.md): `cargo
xtask` builds it with the feature `boundary`. It depends on `ext`, `types`,
`ext-preview-markup` and `ext-preview-code` only, and for that feature on
`plugin-sdk`; `rick` (behind the feature) and `tests` link it, and the plugin
host loads it.
