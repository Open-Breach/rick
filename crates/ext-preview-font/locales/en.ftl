# ext-preview-font — English, the fallback language.

preview-font-file-info = File info
# The sentence a font is shown with: one that uses every letter.
preview-font-sentence = The quick brown fox jumps over the lazy dog

# The rows of the file info.
preview-font-format = Format
preview-font-font = Font
preview-font-family = Family
preview-font-style = Style
preview-font-version = Version
preview-font-glyphs = Glyphs
preview-font-variable-axes = Variable axes
preview-font-designer = Designer
preview-font-licence = Licence
preview-font-embedding = Embedding
preview-font-size = Size
preview-font-truetype = { $format }, TrueType outlines
preview-font-postscript = { $format }, PostScript outlines
preview-font-one-of = { $number } of { $count }
preview-font-unnamed = Unnamed font
preview-font-axis = { $name } { $from } to { $to }
preview-font-more = { $count } more
# $count is the number, $shown the same as it is written.
preview-font-count = { $count ->
    [one] { $shown } glyph
   *[other] { $shown } glyphs
}

# Whether a document may carry the font inside.
preview-font-embedding-ask = Not allowed without permission
preview-font-embedding-bitmaps = Allowed for its bitmaps only
preview-font-embedding-all = Allowed
preview-font-embedding-edit = Allowed, the document may be edited
preview-font-embedding-view = Allowed for viewing and printing

# Why a font could not be shown.
preview-font-not-a-font = the file is no TrueType, OpenType, WOFF or WOFF2 font
preview-font-damaged = the font is damaged or incomplete ({ $reason })
preview-font-too-large = the font is too large to preview ({ $reason })
preview-font-no-characters = the font lists its characters in a way that cannot be read here
preview-font-no-outlines = the font has no outlines to draw; pictures and coloured glyphs are not shown

# The reason in brackets, of the font.
preview-font-reason-unpacks-not = it does not unpack
preview-font-reason-tables-unread = its list of tables cannot be read
preview-font-reason-no-font = it holds no font
preview-font-reason-cut-off = it is cut off
preview-font-reason-no-size = it does not say how large its glyphs are
preview-font-reason-characters-unread = its list of characters cannot be read
preview-font-reason-unpacks-too-large = it unpacks to more than 128 MiB
preview-font-reason-list-too-large = its list of fonts is over 1 MiB
preview-font-reason-picture = the picture
preview-font-reason-file-too-large = the file is larger than 128 MiB
preview-font-reason-unread = reading it failed

# The plugin itself, under Extensions and in the settings.
plugin-preview-font-name = Font preview
plugin-preview-font-description = Previews fonts, TTF, OTF, TTC, WOFF and WOFF2, as a sample of their characters, without installing them.
