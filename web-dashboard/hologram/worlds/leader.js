export function connectLeader(geometry, points) {
  const position = geometry.attributes.position;
  for (let i=0; i<points.length; i++) {
    const {x,y,z} = points[i];
    if (position.getX(i)===Math.fround(x) && position.getY(i)===Math.fround(y)
        && position.getZ(i)===Math.fround(z)) continue;
    geometry.setFromPoints(points);
    if (geometry.boundingSphere) geometry.computeBoundingSphere();
    return;
  }
}
