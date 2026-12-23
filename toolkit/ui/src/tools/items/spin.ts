// 中央物品的轉動：平常慢慢水平旋轉，拖曳時跟著滑鼠，放開後從滑鼠的速度慢慢回到平常的轉速。

/** 平常的轉速（弧度／秒），和遊戲裡的掉落物相同，約 6.3 秒一圈。 */
export const CRUISE = 1;
/** 放開後每過這麼多秒，和平常轉速的差距剩下約三分之一。 */
const SLOWING = 0.8;
/** 最快的轉速（弧度／秒）。再快的話每格轉太多，看起來會像倒轉。 */
const FASTEST = 8 * Math.PI;
/** 放開前多久以內（毫秒）的移動才算速度，所以停住再放開不會甩出去。 */
const RECENT = 100;
/** 上下最多轉多少，才不會翻過去。 */
const STEEPEST = 1.4;

const limit = (value: number, most: number) => Math.max(-most, Math.min(most, value));

export class Spin {
  yaw = 0;
  pitch = 0;
  /** 會不會自己轉。使用者關掉 Windows 的動畫效果時不轉，拖曳放開也馬上停。 */
  moving = true;
  /** 左右、上下的速度（弧度／秒）。 */
  #speed = [CRUISE, 0];
  /** 拖曳中滑鼠最近走過的路：時間（毫秒）和到那時為止轉了多少。沒有在拖曳時是 `null`。 */
  #trail: { time: number; turned: [yaw: number, pitch: number] }[] | null = null;

  #place(yaw: number, pitch: number) {
    this.yaw = yaw % (2 * Math.PI);
    this.pitch = limit(pitch, STEEPEST);
  }

  /** 過了 `seconds` 秒。直接算出這段時間轉了多少，所以和每秒畫幾格無關。 */
  advance(seconds: number) {
    if (this.#trail || !this.moving) return;
    const left = Math.exp(-seconds / SLOWING);
    const [yaw, pitch] = [CRUISE, 0].map((usual, i) => {
      const extra = this.#speed[i] - usual;
      this.#speed[i] = usual + extra * left;
      return usual * seconds + extra * SLOWING * (1 - left);
    });
    this.#place(this.yaw + yaw, this.pitch + pitch);
  }

  /** 直接轉到這個角度，再從停住慢慢恢復平常的轉速。 */
  to(yaw: number, pitch: number) {
    this.#speed = [0, 0];
    this.#place(yaw, pitch);
  }

  /** 按住物品。`time` 是事件的時間（毫秒）。 */
  grab(time: number) {
    this.#trail = [{ time, turned: [0, 0] }];
  }

  /** 拖曳時又轉了多少。 */
  drag(yaw: number, pitch: number, time: number) {
    if (!this.#trail) return;
    const [x, y] = this.#trail.at(-1)!.turned;
    this.#trail.push({ time, turned: [x + yaw, y + pitch] });
    this.#forget(time);
    this.#place(this.yaw + yaw, this.pitch + pitch);
  }

  /** 只留最近的路，加上之前的最後一點當作起點。 */
  #forget(time: number) {
    const trail = this.#trail!;
    while (trail.length > 1 && trail[1].time <= time - RECENT) trail.shift();
  }

  /** 放開：照放開前滑鼠的速度繼續轉。 */
  release(time: number) {
    if (!this.#trail) return;
    this.#forget(time);
    const [from, to] = [this.#trail[0], this.#trail.at(-1)!];
    // 至少算一格的時間，避免除以 0。
    const seconds = Math.max(Math.min(time - from.time, RECENT), 16) / 1000;
    this.#speed = to.turned.map((turned, i) => limit((turned - from.turned[i]) / seconds, FASTEST));
    this.#trail = null;
  }
}
