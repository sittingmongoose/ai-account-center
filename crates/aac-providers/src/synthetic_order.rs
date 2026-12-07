pub(crate) fn synthetic_bucket_orders(
    buckets: &[(String, u64)],
    provider_order: u64,
) -> Vec<(String, u64)> {
    let mut rows = buckets.to_vec();
    rows.sort_by(|(left_id, left_order), (right_id, right_order)| {
        left_order
            .cmp(right_order)
            .then_with(|| left_id.cmp(right_id))
    });
    rows.into_iter()
        .enumerate()
        .map(|(index, (id, _))| {
            let order = provider_order
                .checked_add(1)
                .and_then(|first| first.checked_add(index as u64))
                .expect("synthetic tool bucket order range");
            assert!(
                order <= u64::from(u32::MAX),
                "synthetic tool bucket order {order} exceeds u32::MAX"
            );
            (id, order)
        })
        .collect()
}
