/** As much of an element as the tests of the page need, without a browser. */
export class FakeElement extends EventTarget {
  hidden = false;
  className = '';
  children: FakeElement[] = [];
  parentNode: FakeElement | null = null;
  attributes: Record<string, string> = {};
  properties: Record<string, string> = {};
  style = { setProperty: (name: string, value: string) => (this.properties[name] = value) };
  classes = new Set<string>();
  classList = {
    add: (name: string) => this.classes.add(name),
    remove: (...names: string[]) => names.forEach((name) => this.classes.delete(name)),
    toggle: (name: string, on: boolean) => (on ? this.classes.add(name) : this.classes.delete(name)),
  };
  // Of an image.
  alt?: string;
  src = '';
  draggable = true;
  decoding = 'auto';
  loading = 'eager';
  complete = false;
  naturalWidth = 0;
  private text = '';

  constructor(readonly tag = 'div') {
    super();
  }

  get textContent(): string {
    return this.text + this.children.map((child) => child.textContent).join('');
  }

  set textContent(text: string) {
    this.replaceChildren();
    this.text = text;
  }

  replaceChildren(...children: FakeElement[]) {
    for (const child of this.children) child.parentNode = null;
    this.text = '';
    this.children = children;
    for (const child of children) child.parentNode = this;
  }

  remove() {
    const parent = this.parentNode;
    if (!parent) return;
    parent.children = parent.children.filter((child) => child !== this);
    this.parentNode = null;
  }

  setAttribute(name: string, value: string) {
    this.attributes[name] = value;
  }

  removeAttribute(name: string) {
    delete this.attributes[name];
  }

  /** The image that is a child of this, if any. */
  get picture(): FakeElement | undefined {
    return this.children.find((child) => child.tag === 'img');
  }

  /** This and what is below it that has the class, as `querySelectorAll` finds. */
  withClass(name: string): FakeElement[] {
    const below = this.children.flatMap((child) => child.withClass(name));
    return this.classes.has(name) ? [this, ...below] : below;
  }

  /** Has the image arrive, as the browser would tell it. */
  arrive() {
    this.complete = true;
    this.naturalWidth = 256;
    this.dispatchEvent(new Event('load'));
  }
}
