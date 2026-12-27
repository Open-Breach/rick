//! A large answer goes over in pieces.

use futures::StreamExt as _;
use types::Error;

use crate::contract::BATCH;
use crate::link::in_batches;

/// The pieces of one batch of `count` numbers.
fn pieces(count: usize) -> Vec<Vec<usize>> {
    let whole = async move { Ok::<_, Error>((0..count).collect()) };
    let pieces = in_batches(futures::stream::once(whole).boxed());
    let pieces: Vec<_> = futures::executor::block_on(pieces.collect());
    pieces.into_iter().map(Result::unwrap).collect()
}

/// All are there at once until the first is sent, so none may keep room for
/// what came after it: a folder of an archive with 200 000 entries took
/// gigabytes.
#[test]
fn the_pieces_of_a_large_batch_hold_no_more_than_it() {
    let count = 40 * BATCH + 1;
    let sent = pieces(count);
    assert!(sent.iter().all(|piece| piece.len() <= BATCH));
    let room: usize = sent.iter().map(Vec::capacity).sum();
    assert!(room <= 2 * count, "room for {room} of {count}");
    assert!(sent.into_iter().flatten().eq(0..count));
}

#[test]
fn a_batch_that_fits_is_one_piece_also_when_empty() {
    assert_eq!(pieces(0), [Vec::<usize>::new()]);
    assert_eq!(pieces(BATCH).len(), 1);
    assert_eq!(pieces(BATCH + 1).len(), 2);
}
