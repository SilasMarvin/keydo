use super::*;

const FIRST: BufferId = BufferId::new(1);
const SECOND: BufferId = BufferId::new(2);
const THIRD: BufferId = BufferId::new(3);
const FOURTH: BufferId = BufferId::new(4);

fn jump(buffer: BufferId) -> Jump {
    Jump::new(buffer, Vec::new(), 0)
}

fn buffers(list: &JumpList) -> Vec<BufferId> {
    list.jumps().map(Jump::buffer).collect()
}

#[test]
fn a_push_moves_past_the_newest_jump() {
    let mut list = JumpList::default();
    list.push(jump(FIRST));
    list.push(jump(SECOND));

    assert_eq!(buffers(&list), [FIRST, SECOND]);
    assert!(list.at_head());
}

#[test]
fn every_pushed_jump_gets_its_own_id() {
    let mut list = JumpList::default();
    list.push(jump(FIRST));
    list.push(jump(FIRST));
    let ids: Vec<JumpId> = list.jumps().map(Jump::id).collect();

    assert_ne!(ids[0], ids[1]);
    assert_eq!(list.position(ids[1]), Some(1));
    assert_eq!(ids[1].to_string().parse(), Ok(ids[1]));
}

#[test]
fn the_oldest_jump_goes_once_the_list_is_full() {
    let mut list = JumpList::default();
    let oldest = BufferId::new(0);
    for buffer in 0..CAPACITY as u64 {
        assert!(list.push(jump(BufferId::new(buffer))).is_empty());
    }
    let newest = BufferId::new(CAPACITY as u64);

    let evicted = list.push(jump(newest));

    assert_eq!(evicted.iter().map(Jump::buffer).collect::<Vec<_>>(), [oldest]);
    assert_eq!(list.len(), CAPACITY);
    assert_eq!(list.newest().map(Jump::buffer), Some(newest));
}

#[test]
fn truncating_forgets_what_lies_ahead() {
    let mut list = JumpList::default();
    for buffer in [FIRST, SECOND, THIRD, FOURTH] {
        list.push(jump(buffer));
    }
    list.set_current(1);

    let dropped = list.truncate_forward();

    assert_eq!(dropped.iter().map(Jump::buffer).collect::<Vec<_>>(), [SECOND, THIRD, FOURTH]);
    assert_eq!(buffers(&list), [FIRST]);
    assert!(list.at_head());
}

#[test]
fn retaining_keeps_the_window_at_the_same_jump() {
    let mut list = JumpList::default();
    for buffer in [FIRST, SECOND, FIRST, THIRD] {
        list.push(jump(buffer));
    }
    list.set_current(3);

    let dropped = list.retain(|jump| jump.buffer() != FIRST);

    assert_eq!(dropped.len(), 2);
    assert_eq!(buffers(&list), [SECOND, THIRD]);
    assert_eq!(list.get(list.current()).map(Jump::buffer), Some(THIRD));
}
