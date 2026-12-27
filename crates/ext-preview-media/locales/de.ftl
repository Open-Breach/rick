# ext-preview-media — Deutsch. Anrede: du.

preview-media-file-info = Dateiinfo
preview-media-tags = Tags
preview-media-stream-details = Details zu den Datenströmen

# Die Formate
preview-media-mp3 = MP3-Audio
preview-media-wav = WAV-Audio
preview-media-mp4 = MP4-Video
preview-media-avi = AVI-Video
preview-media-mkv = MKV-Video
preview-media-webm = WebM-Video
preview-media-flac = FLAC-Audio
preview-media-ogg = Ogg-Audio
preview-media-opus = Opus-Audio
preview-media-ogg-video = Ogg-Video
preview-media-aac = AAC-Audio

# Die Zeilen der Dateiinfo
preview-media-kind = Typ
preview-media-duration = Dauer
preview-media-dimensions = Abmessungen
preview-media-frame-rate = Bildrate
preview-media-video-codec = Video-Codec
preview-media-audio-codec = Audio-Codec
preview-media-uncompressed = Unkomprimiert
preview-media-sample-rate = Abtastrate
preview-media-channels = Kanäle
preview-media-mono = Mono
preview-media-stereo = Stereo
preview-media-channel-count = { $count } Kanäle
preview-media-bit-rate = Bitrate
preview-media-size = Größe
preview-media-playback = Wiedergabe
preview-media-no-audio-device = kein Audiogerät

# Die Zeilen der Datenströme
preview-media-container = Container
preview-media-video = Video
preview-media-audio = Audio
preview-media-interlaced = Zeilensprung

# Die Zeilen der Tags
preview-media-tag-title = Titel
preview-media-tag-artist = Interpret
preview-media-tag-album = Album
preview-media-tag-album-artist = Albuminterpret
preview-media-tag-year = Jahr
preview-media-tag-date = Datum
preview-media-tag-track = Titelnummer
preview-media-tag-track-of = { $track } von { $total }
preview-media-tag-tracks = Anzahl der Titel
preview-media-tag-genre = Genre
preview-media-tag-comment = Kommentar
preview-media-tag-composer = Komponist
preview-media-tag-copyright = Copyright
preview-media-tag-encoder = Encoder
preview-media-tag-description = Beschreibung
preview-media-tag-language = Sprache
preview-media-tag-software = Software

# Warum die Datei nicht abgespielt wird
preview-media-not-built = Keine Wiedergabe möglich: Diese Medienvorschau wurde ohne GStreamer-Unterstützung gebaut.
preview-media-too-large = die Datei liegt bei einem anderen Anbieter und ist größer als { $limit }
preview-media-not-initialised = GStreamer konnte nicht gestartet werden: { $reason }
preview-media-missing-plug-in = GStreamer fehlt ein Plug-in für diese Datei: { $what }. Installiere das GStreamer-Paket, das es enthält (unter Linux gstreamer1.0-plugins-good, -bad, -ugly oder gstreamer1.0-libav).
preview-media-not-played = GStreamer konnte diese Datei nicht abspielen: { $reason }
preview-media-timed-out = GStreamer hat nicht rechtzeitig geantwortet
preview-media-cancelled = abgebrochen

preview-media-pcm = PCM, { $bits } Bit
preview-media-pcm-float = PCM, { $bits } Bit, Gleitkomma
preview-media-wave-format = WAVE-Format 0x{ $number }
preview-media-flac-depth = FLAC, { $bits } Bit
preview-media-not-media = das ist keine Mediendatei, die diese Vorschau abspielen kann
preview-media-not-prepared = die Wiedergabe ließ sich nicht vorbereiten

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-media-name = Medien-Vorschau
plugin-preview-media-description = Spielt Audio und Video mit GStreamer ab: mit Steuerung, Wellenform, Cover, Tags und Angaben zu den Datenströmen.
