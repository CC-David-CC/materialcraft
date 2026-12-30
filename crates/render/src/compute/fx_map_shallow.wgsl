// The header counts connected leaves only. Each shallow tree fits one block.
fn shallow_rank(index: u32) -> u32 {
    if settings.shallow_order.x == 0u { return index; }
    var start = index - 1u;
    var length = (records.count - 1u) / 4u;
    if settings.shallow_order.y != 0u {
        // Skip the root and the extra parent before each quartet of grandchildren.
        length = (records.count - 5u) / 16u;
        start = index - 2u - (index - 2u) / (4u * length + 1u);
    }
    let stream = start / length;
    let packed = settings.shallow_order[stream / 4u];
    let rank = (packed >> (8u * (stream % 4u))) & 255u;
    return rank * length + start % length;
}
