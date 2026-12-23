const heights = { h3: 36, button: 48 };

export class Part {
  #height;
  #top = 0;
  #attributes = new Map();
  #listeners = [];
  nodes = [];
  parentElement = null;
  dataset = {};
  className = '';
  hidden = false;
  clientHeight = 0;
  clientWidth = 0;
  offsetLeft = 0;
  offsetWidth = 0;
  scrollLeft = 0;
  style = { setProperty(name, value) { this[name] = value; } };
  classList = { toggle(name, on) { this[name] = on; } };

  constructor(tag = 'div', height = heights[tag] ?? 20) {
    this.tag = tag;
    this.#height = height;
  }

  get children() { return this.nodes.filter(node => node instanceof Part); }
  get textContent() { return this.nodes.map(node => node.textContent ?? node).join(''); }
  set textContent(text) { this.replaceChildren(String(text)); }

  contains(part) {
    for (let at = part; at; at = at.parentElement) if (at === this) return true;
    return false;
  }

  detach() {
    if (!this.parentElement) return;
    if (this.contains(document.activeElement)) document.activeElement = null;
    this.parentElement.nodes = this.parentElement.nodes.filter(node => node !== this);
    this.parentElement = null;
  }

  insert(at, nodes) {
    for (const node of nodes) if (node instanceof Part) node.detach();
    this.nodes.splice(at < 0 ? this.nodes.length : at, 0, ...nodes);
    for (const node of nodes) if (node instanceof Part) node.parentElement = this;
  }

  append(...nodes) { this.insert(-1, nodes); }

  replaceChildren(...nodes) {
    for (const child of this.children) child.detach();
    this.nodes = [];
    this.append(...nodes);
    this.scrollTop = this.#top;
  }

  after(node) {
    node.detach();
    this.parentElement.insert(this.parentElement.nodes.indexOf(this) + 1, [node]);
  }

  get nextElementSibling() {
    const siblings = this.parentElement?.children ?? [];
    return siblings[siblings.indexOf(this) + 1] ?? null;
  }

  get offsetHeight() { return this.hidden ? 0 : this.#height; }
  get offsetTop() {
    const siblings = this.parentElement.children;
    return siblings.slice(0, siblings.indexOf(this)).reduce((sum, part) => sum + part.offsetHeight, 0);
  }
  get scrollHeight() { return this.children.reduce((sum, part) => sum + part.offsetHeight, 0); }
  get scrollTop() { return this.#top; }
  set scrollTop(top) { this.#top = Math.max(0, Math.min(top, this.scrollHeight - this.clientHeight)); }

  setAttribute(name, value) { this.#attributes.set(name, String(value)); }
  getAttribute(name) { return this.#attributes.get(name) ?? null; }

  matches(selector) {
    if (selector.includes(', ')) return selector.split(', ').some(part => this.matches(part));
    if (/^\w+$/.test(selector)) return this.tag === selector;
    if (selector.startsWith('.')) return this.className.split(' ').includes(selector.slice(1));
    const [, name, value] = selector.match(/^\[([\w-]+)(?:=(\w+))?\]$/);
    const own = name.startsWith('data-') ? this.dataset[name.slice(5)] : this.getAttribute(name);
    return value === undefined ? own != null : own === value;
  }
  closest(selector) { return this.matches(selector) ? this : this.parentElement?.closest(selector) ?? null; }
  querySelectorAll(selector) {
    return this.children.flatMap(child => [...child.matches(selector) ? [child] : [], ...child.querySelectorAll(selector)]);
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] ?? null; }

  focus() {
    for (let at = this; at; at = at.parentElement) if (at.hidden || at.disabled) return;
    if (this.tag === 'button' || this.tabIndex === -1) document.activeElement = this;
  }
  addEventListener(type, run) { this.#listeners.push({ type, run }); }
  send(type, target = this) {
    for (const listener of this.#listeners) if (listener.type === type) listener.run({ type, target });
    this.parentElement?.send(type, target);
  }
  click() {
    this.onclick?.();
    this.send('click');
  }
}

export function pageStandIn(t) {
  const before = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const value = { activeElement: null, createElement: tag => new Part(tag) };
  Object.defineProperty(globalThis, 'document', { value, configurable: true });
  t.after(() => before ? Object.defineProperty(globalThis, 'document', before) : delete globalThis.document);
}
