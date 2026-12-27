# ext-preview-mail — Deutsch. Anrede: du.

preview-mail-file-info = Dateiinfo
# Der Schalter der Werkzeugleiste zwischen Nachricht und Quelltext.
preview-mail-rendered = Gerendert

# Die Kopfzeilen über einer Nachricht und die Zeilen der Dateiinfo.
preview-mail-subject = Betreff
preview-mail-from = Von
preview-mail-to = An
preview-mail-cc = Cc
preview-mail-date = Datum
preview-mail-protection = Schutz
preview-mail-size = Größe
preview-mail-no-subject = Kein Betreff
# Nach den ersten von vielen Empfängern oder Anhängen.
preview-mail-more = und { $count } weitere

# Die Liste der Anhänge: ihre Überschrift und ihre Spalten, mit der Größe
# von oben.
preview-mail-attachments = Anhänge
preview-mail-name = Name
preview-mail-type = Typ
# Ein Anhang ohne Namen.
preview-mail-unnamed = Unbenannt

# Was über dem Text einer Nachricht steht oder an seiner Stelle.
preview-mail-damaged = Diese Nachricht ist beschädigt oder unvollständig. Gezeigt wird, was sich davon lesen lässt.
preview-mail-is-encrypted = Diese Nachricht ist verschlüsselt, ihr Text lässt sich nicht zeigen.
preview-mail-is-packed = Der Text dieser Nachricht ist in ihre Signatur gepackt und lässt sich nicht zeigen. Die Signatur ist nicht geprüft.
preview-mail-is-signed = Diese Nachricht ist signiert. Die Signatur ist nicht geprüft.
preview-mail-no-text = Diese Nachricht hat keinen Text.

# Die Zeile unter der Nachricht.
preview-mail-format = E-Mail
preview-mail-attachment-count = { $count ->
    [one] { $count } Anhang
   *[other] { $count } Anhänge
}
preview-mail-signed = signiert, nicht geprüft
preview-mail-encrypted = verschlüsselt
preview-mail-cut = nur der Anfang des Textes gezeigt
preview-mail-web = { $count ->
    [one] { $count } Bild aus dem Web nicht geladen
   *[other] { $count } Bilder aus dem Web nicht geladen
}

# Warum sich eine Datei nicht zeigen lässt.
preview-mail-no-mail = das ist keine E-Mail: Am Anfang stehen nicht die Kopfzeilen einer Nachricht
preview-mail-too-large = die Nachricht ist zu groß für eine Vorschau (mehr als { $size })
preview-mail-unread = die Nachricht ist beschädigt und ließ sich nicht lesen

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-mail-name = E-Mail-Vorschau
plugin-preview-mail-description = Zeigt gespeicherte E-Mails (EML): die Kopfzeilen, den Text mit seinen Bildern und eine Liste der Anhänge. Aus dem Web wird nichts geladen.
