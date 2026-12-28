//! Who goes where a room is full and it is known whose each one is (finding
//! N8 of the second review of 27 December 2026).

use super::*;

/// Lets these in, one after the other, and says which had to go.
async fn gone(most: usize, whose: &[Option<u32>]) -> Vec<usize> {
    let room = Arc::new(Knocks::default());
    let standing: Vec<Knocking> = whose
        .iter()
        .map(|whose| room.enter_from(*whose, most))
        .collect();
    let mut gone = Vec::new();
    for (at, one) in standing.iter().enumerate() {
        let goes = timeout(Duration::from_millis(5), one.sent_away()).await;
        if goes.is_ok() {
            gone.push(at);
        }
    }
    gone
}

/// Fails if the oldest goes whoever it is of (`Knocks::next_to_go` without
/// its count): the one of program 7 would go for the crowd of program 9.
#[tokio::test(start_paused = true)]
async fn the_oldest_of_the_program_with_the_most_goes() {
    let (client, crowd) = (Some(7), Some(9));
    assert_eq!(gone(3, &[client, crowd, crowd]).await, [0_usize; 0]);
    assert_eq!(gone(3, &[client, crowd, crowd, crowd]).await, [1]);
    let long = [client, crowd, crowd, crowd, crowd, crowd];
    assert_eq!(gone(3, &long).await, [1, 2, 3]);
    // The client comes into a room that is full of them.
    assert_eq!(gone(3, &[crowd, crowd, crowd, client]).await, [0]);
    // One nobody can name is one of a program of its own.
    assert_eq!(gone(3, &[client, None, None, None]).await, [1]);
}

/// Fails if the newcomer goes where every program has the same number.
#[tokio::test(start_paused = true)]
async fn among_equals_the_oldest_goes_and_never_the_newcomer() {
    let each_its_own = [Some(1), Some(2), Some(3), Some(4), Some(5)];
    assert_eq!(gone(3, &each_its_own).await, [0, 1]);
    assert_eq!(gone(1, &[Some(1), Some(2)]).await, [0]);
    // A room for none is one for one.
    assert_eq!(gone(0, &[Some(1), Some(2)]).await, [0]);
}
