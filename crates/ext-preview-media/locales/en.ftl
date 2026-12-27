# ext-preview-media — English, the fallback language.

preview-media-file-info = File info
preview-media-tags = Tags
preview-media-stream-details = Stream details

# The formats
preview-media-mp3 = MP3 audio
preview-media-wav = WAV audio
preview-media-mp4 = MP4 video
preview-media-avi = AVI video
preview-media-mkv = MKV video
preview-media-webm = WebM video
preview-media-flac = FLAC audio
preview-media-ogg = Ogg audio
preview-media-opus = Opus audio
preview-media-ogg-video = Ogg video
preview-media-aac = AAC audio

# The rows of File info
preview-media-kind = Kind
preview-media-duration = Duration
preview-media-dimensions = Dimensions
preview-media-frame-rate = Frame rate
preview-media-video-codec = Video codec
preview-media-audio-codec = Audio codec
preview-media-uncompressed = Uncompressed
preview-media-sample-rate = Sample rate
preview-media-channels = Channels
preview-media-mono = mono
preview-media-stereo = stereo
preview-media-channel-count = { $count } channels
preview-media-bit-rate = Bit rate
preview-media-size = Size
preview-media-playback = Playback
preview-media-no-audio-device = no audio device

# The rows of Stream details
preview-media-container = Container
preview-media-video = Video
preview-media-audio = Audio
preview-media-interlaced = interlaced

# The rows of Tags
preview-media-tag-title = Title
preview-media-tag-artist = Artist
preview-media-tag-album = Album
preview-media-tag-album-artist = Album artist
preview-media-tag-year = Year
preview-media-tag-date = Date
preview-media-tag-track = Track
preview-media-tag-track-of = { $track } of { $total }
preview-media-tag-tracks = Tracks
preview-media-tag-genre = Genre
preview-media-tag-comment = Comment
preview-media-tag-composer = Composer
preview-media-tag-copyright = Copyright
preview-media-tag-encoder = Encoder
preview-media-tag-description = Description
preview-media-tag-language = Language
preview-media-tag-software = Software

# Why the file does not play
preview-media-not-built = Playback is not available: this build of the media previewer has no GStreamer support.
preview-media-too-large = the file is on another provider and larger than { $limit }
preview-media-not-initialised = GStreamer could not be initialised: { $reason }
preview-media-missing-plug-in = GStreamer is missing a plug-in for this file: { $what }. Install the GStreamer package that provides it (on Linux gstreamer1.0-plugins-good, -bad, -ugly or gstreamer1.0-libav).
preview-media-not-played = GStreamer could not play this file: { $reason }
preview-media-timed-out = GStreamer did not answer in time
preview-media-cancelled = cancelled

preview-media-pcm = PCM { $bits }-bit
preview-media-pcm-float = PCM { $bits }-bit float
preview-media-wave-format = WAVE format 0x{ $number }
preview-media-flac-depth = FLAC { $bits }-bit
preview-media-not-media = not a media file this previewer plays
preview-media-not-prepared = the pipeline failed to preroll

# The plugin itself, in the Extensions dialogue and the settings.
plugin-preview-media-name = Media preview
plugin-preview-media-description = Plays audio and video with GStreamer: transport, waveform, cover art, tags and stream details.
