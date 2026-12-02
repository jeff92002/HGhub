use super::*;

#[test]
fn host_operation_counts_are_bounded_and_reusable() {
    let mut budget = HostOperationBudget::default();
    for index in 0..MAX_HOST_OPERATIONS_PER_CALL {
        budget
            .reserve(&format!("call-{index}"), "scope", 1)
            .unwrap();
    }
    assert_eq!(
        budget.reserve("call-overflow", "scope", 1).unwrap_err().code,
        "RATE_LIMITED"
    );
    for index in 0..MAX_HOST_OPERATIONS_PER_CALL {
        budget.release(&format!("call-{index}"));
    }

    for index in 0..MAX_HOST_OPERATIONS_PER_PLUGIN {
        budget
            .reserve(
                &format!("plugin-{index}"),
                &format!("scope-{}", index / MAX_HOST_OPERATIONS_PER_CALL),
                1,
            )
            .unwrap();
    }
    assert_eq!(
        budget
            .reserve("plugin-overflow", "unused-scope", 1)
            .unwrap_err()
            .code,
        "RATE_LIMITED"
    );
    budget.release("plugin-0");
    budget
        .reserve("plugin-replacement", "unused-scope", 1)
        .unwrap();
}

#[test]
fn host_operation_bytes_are_bounded_and_cleared() {
    let mut budget = HostOperationBudget::default();
    budget
        .reserve("full", "scope", MAX_HOST_OPERATION_BYTES_PER_CALL)
        .unwrap();
    assert_eq!(
        budget.reserve("overflow", "scope", 1).unwrap_err().code,
        "RATE_LIMITED"
    );
    budget.clear();
    budget.reserve("after-rebuild", "scope", 1).unwrap();
    assert_eq!(budget.total.count, 1);
    assert_eq!(budget.total.bytes, 1);
}
