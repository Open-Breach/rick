# ext-preview-mail — English, the fallback language.

preview-mail-file-info = File info
# The toolbar's switch between the message and its source.
preview-mail-rendered = Rendered

# The headers on top of a message, and the rows of the file info.
preview-mail-subject = Subject
preview-mail-from = From
preview-mail-to = To
preview-mail-cc = Cc
preview-mail-date = Date
preview-mail-protection = Protection
preview-mail-size = Size
preview-mail-no-subject = No subject
# After the first ones of many recipients or attachments.
preview-mail-more = and { $count } more

# The list of the attachments: its heading and its columns, with the size
# above.
preview-mail-attachments = Attachments
preview-mail-name = Name
preview-mail-type = Type
# An attachment without a name.
preview-mail-unnamed = Unnamed

# What stands above the text of a message, or in place of it.
preview-mail-damaged = This message is damaged or incomplete. What can be read of it is shown.
preview-mail-is-encrypted = This message is encrypted, so its text cannot be shown.
preview-mail-is-packed = The text of this message is packed into its signature, so it cannot be shown. The signature is not checked.
preview-mail-is-signed = This message is signed. The signature is not checked.
preview-mail-no-text = This message has no text.

# The line under the message.
preview-mail-format = E-mail
preview-mail-attachment-count = { $count ->
    [one] { $count } attachment
   *[other] { $count } attachments
}
preview-mail-signed = signed, not checked
preview-mail-encrypted = encrypted
preview-mail-cut = only the start of the text shown
preview-mail-web = { $count ->
    [one] { $count } picture from the web not loaded
   *[other] { $count } pictures from the web not loaded
}

# Why a file could not be shown.
preview-mail-no-mail = this is no e-mail message: it does not start with the headers of one
preview-mail-too-large = the message is too large to preview (more than { $size })
preview-mail-unread = the message is damaged and could not be read

# The plugin itself, under Extensions and in the settings.
plugin-preview-mail-name = E-mail preview
plugin-preview-mail-description = Previews saved e-mail messages (EML): the headers, the text with its pictures and a list of the attachments. Nothing is loaded from the web.
