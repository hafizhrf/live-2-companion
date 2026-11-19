// "May I…?" card above Huohuo's head: Claude wants to use a tool the laptop access does not
// pre-approve. Shown in the speech bubble's place (same anchor, same style) with Allow / Deny.
// The conversation window shows the same request; whichever is answered first wins.
import { brain, type Approval } from "./brain";

export class ApprovalCard {
  private queue: Approval[] = [];
  private readonly title: HTMLElement;
  private readonly desc: HTMLElement;
  private readonly detail: HTMLElement;
  /** Called when the card appears (true) or goes away (false). */
  onShowChange: (shown: boolean) => void = () => {};

  constructor(private readonly card: HTMLElement) {
    this.title = card.querySelector(".ask-title") as HTMLElement;
    this.desc = card.querySelector(".ask-desc") as HTMLElement;
    this.detail = card.querySelector(".ask-detail") as HTMLElement;
    card.querySelector(".ask-allow")!.addEventListener("click", () => this.answer(true));
    card.querySelector(".ask-deny")!.addEventListener("click", () => this.answer(false));
  }

  async start(): Promise<void> {
    await brain.on.approval((a) => this.add(a));
    await brain.on.approvalDone(({ id }) => this.remove(id));
    (await brain.snapshot()).approvals.forEach((a) => this.add(a));
  }

  get showing(): boolean {
    return this.card.classList.contains("show");
  }

  /** True when (x, y) is on the card — used by the widget's click-through hit-test. */
  hits(x: number, y: number): boolean {
    if (!this.showing) return false;
    const r = this.card.getBoundingClientRect();
    return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom + 8;
  }

  private add(a: Approval): void {
    if (this.queue.some((q) => q.id === a.id)) return;
    this.queue.push(a);
    if (this.queue.length === 1) this.present();
  }

  private remove(id: string): void {
    const wasFirst = this.queue[0]?.id === id;
    this.queue = this.queue.filter((q) => q.id !== id);
    if (wasFirst) this.present();
  }

  private answer(allow: boolean): void {
    const current = this.queue[0];
    if (!current) return;
    this.remove(current.id); // optimistic: the core confirms with approval-done
    void brain.approve(current.id, allow);
  }

  private present(): void {
    const a = this.queue[0];
    if (!a) {
      if (this.showing) {
        this.card.classList.remove("show");
        this.onShowChange(false);
      }
      return;
    }
    this.title.textContent = `May I use ${a.tool}?`;
    this.desc.textContent = a.description;
    this.detail.textContent = a.detail;
    this.detail.hidden = !a.detail || a.detail === a.description;
    if (!this.showing) {
      this.card.classList.add("show");
      this.onShowChange(true);
    }
  }
}
