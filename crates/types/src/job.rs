/// What a job does, as the code that starts it declares it: how the host
/// decides what to draw beside the job, so nothing is read out of its
/// title, which is only for the user.
///
/// ```
/// use types::JobKind;
///
/// assert_eq!(JobKind::default(), JobKind::Other);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum JobKind {
    /// Copies files or folders.
    Copy,
    /// Moves files or folders.
    Move,
    /// Packs or unpacks an archive.
    Archive,
    /// Brings remote files to this machine.
    Download,
    /// Anything else.
    #[default]
    Other,
}
