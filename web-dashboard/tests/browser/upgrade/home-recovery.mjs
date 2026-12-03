const isObject = (value) => !!value && typeof value === 'object' && !Array.isArray(value);

export function homeSubstitutes(homeView) {
  return new Map([
    ['/api/views/home', (real) =>
      isObject(real) && !real.decline && isObject(real.view) &&
      real.schemaVersion === homeView.schemaVersion && real.view.version === homeView.view.version
        ? { ...real, ...homeView }
        : null],
    ['/api/accounts/dashboard', (real) => (isObject(real) ? homeView.dashboard : null)],
    ['/api/claude/desktop-profiles', (real) => (isObject(real) ? { ...real, profiles: homeView.profiles } : null)],
    ['/api/antigravity/profiles', (real) => (isObject(real) ? homeView.antigravity : null)],
  ]);
}
