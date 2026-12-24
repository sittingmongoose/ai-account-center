export function markChanged(attribute, start, count) {
  attribute.clearUpdateRanges();
  attribute.addUpdateRange(start, count);
  attribute.needsUpdate = true;
}
