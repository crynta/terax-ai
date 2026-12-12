use super::mask_key;

#[test]
fn masked_reads_never_return_a_whole_saved_key() {
    assert_eq!(mask_key("short"), "•••••");
    assert_eq!(mask_key("abcd-12345-efgh"), "abcd••••••••efgh");
    assert_eq!(mask_key("éérø"), "••••");
}
