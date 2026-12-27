# ext-preview-notebook — English, the fallback language.

preview-notebook-file-info = File info
# The switch between the document and the source.
preview-notebook-rendered = Rendered

# The rows of the file info.
preview-notebook-format = Format
preview-notebook-title = Title
preview-notebook-kernel = Kernel
preview-notebook-language = Language
preview-notebook-cells = Cells
preview-notebook-size = Size
preview-notebook-source = Source
preview-notebook-first = the first { $size } shown
preview-notebook-preview = Preview

# The line under the notebook.
preview-notebook-cell-count = { $count ->
    [one] { $count } cell
   *[other] { $count } cells
}
preview-notebook-cells-shown = { $count ->
    [one] first cell shown
   *[other] first { $count } cells shown
}
preview-notebook-left-out = { $count ->
    [one] { $count } picture not shown
   *[other] { $count } pictures not shown
}

# Lines in the document, in place of what is not there.
preview-notebook-empty = This notebook has no cells.
preview-notebook-more-cells = The notebook goes on: { $shown } of its { $count } cells are shown.
preview-notebook-more-outputs = { $count ->
    [one] { $count } more result, not shown
   *[other] { $count } more results, not shown
}
preview-notebook-cut = Cut off here, it goes on in the file.
preview-notebook-interactive = interactive output, not shown
preview-notebook-no-picture = picture, not shown
# $kind is a type of file: SVG, application/pdf.
preview-notebook-not-shown = output of the type { $kind }, not shown

# Why a notebook is shown as its source.
preview-notebook-old = source only, the notebook has the old format { $version }
preview-notebook-damaged = source only, the notebook is damaged or incomplete ({ $reason })
preview-notebook-too-large = source only, the notebook is larger than { $size }

# The reason in brackets, of the notebook.
preview-notebook-reason-ends = it breaks off in line { $line }
preview-notebook-reason-syntax = line { $line }, column { $column }
preview-notebook-reason-no-cells = it has no cells
preview-notebook-reason-unread = reading it failed

# The plugin itself, under Extensions and in the settings.
plugin-preview-notebook-name = Notebook preview
plugin-preview-notebook-description = Previews Jupyter notebooks: the text, the code and its results, with a switch to the source.
