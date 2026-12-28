# ext-preview-3d — English, the fallback language.

preview-3d-file-info = File info
preview-3d-triangle-budget-for-previews = Triangle budget for previews

# The rows of File info
preview-3d-format = Format
preview-3d-stl-binary = STL (binary)
preview-3d-face-count = Faces
preview-3d-missing-face-count = Faces not shown
preview-3d-triangle-count = Triangles
preview-3d-bounding-box = Bounding box
preview-3d-object-count = Objects
preview-3d-units = Units
preview-3d-micron = micron
preview-3d-millimeter = millimeter
preview-3d-centimeter = centimeter
preview-3d-inch = inch
preview-3d-foot = foot
preview-3d-meter = meter
preview-3d-preview = Preview
preview-3d-decimated-to = decimated to { $triangles } triangles (budget { $budget })
preview-3d-renderer = Renderer
preview-3d-renderer-not-available = not available: { $reason }
preview-3d-adapter-through = { $adapter } through { $backend }
preview-3d-size = Size
preview-3d-rendering = Rendering

# What a STEP file says of itself
preview-3d-step-schema = Schema
preview-3d-step-parts = Parts
preview-3d-step-different-parts = { $parts }, { $different } different
preview-3d-step-author = Author
preview-3d-step-program = Program

# What a 3MF says of itself: the names the format gives its metadata
preview-3d-3mf-title = Title
preview-3d-3mf-designer = Designer
preview-3d-3mf-description = Description
preview-3d-3mf-copyright = Copyright
preview-3d-3mf-license-terms = LicenseTerms
preview-3d-3mf-rating = Rating
preview-3d-3mf-creation-date = CreationDate
preview-3d-3mf-modification-date = ModificationDate
preview-3d-3mf-application = Application

# The status line. $count is the number, $shown the same as it is written:
# 1 500 000.
preview-3d-faces = { $count ->
    [one] { $shown } face
   *[other] { $shown } faces
}
preview-3d-triangles = { $shown } triangles
preview-3d-missing-faces = { $count ->
    [one] { $shown } face not shown
   *[other] { $shown } faces not shown
}
preview-3d-objects = { $count ->
    [one] { $shown } object
   *[other] { $shown } objects
}
preview-3d-decimated = decimated to { $triangles } triangles for the preview
preview-3d-first-shown = first { $size } shown

# Why there is no picture
preview-3d-not-available = 3D rendering is not available: { $reason }
preview-3d-not-rendered = not rendered: { $reason }
preview-3d-not-stl = not an STL file: { $reason }
preview-3d-not-obj = not an OBJ file: { $reason }
preview-3d-not-3mf = not a 3MF file: { $reason }
preview-3d-step-cancelled = cancelled
preview-3d-step-damaged = the file is damaged or cut short
preview-3d-step-header = the file's header could not be read
preview-3d-step-empty = the file has no surfaces to draw
preview-3d-step-broken = { $missing } of { $total } faces could not be read
preview-3d-step-too-large = the model is too large for a preview
preview-3d-step-too-slow = the model takes too long to read
preview-3d-step-busy = other STEP files are still being read
preview-3d-step-failed = the file could not be read
preview-3d-no-adapter = no graphics adapter: { $error }
preview-3d-no-device = no graphics device: { $error }
preview-3d-graphics-error = graphics error: { $error }
preview-3d-out-of-memory = graphics memory exhausted: { $error }
preview-3d-not-read-back = the frame could not be read back: { $error }

# Why a 3MF file has no picture; the toggle between picture and source.
preview-3d-3mf-no-zip = not a zip archive: { $error }
preview-3d-3mf-no-model = no 3D model part in the package
preview-3d-3mf-too-large = the model part is larger than { $bytes } bytes
preview-3d-3mf-unread = reading the model part: { $error }
preview-3d-3mf-encoding = the model part is not UTF-8
preview-3d-3mf-xml = the model part is not well-formed XML: { $error }
preview-3d-3mf-no-element = the model part has no model element
preview-3d-rendered = Rendered

preview-3d-file-too-large = 3D model larger than 1 GiB
preview-3d-not-a-model = not a 3D model this previewer renders

# The plugin itself, in the Extensions dialogue and the settings.
plugin-preview-3d-name = 3D model preview
