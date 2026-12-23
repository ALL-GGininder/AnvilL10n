// 中央物品的轉動：平常慢慢水平旋轉，拖曳時跟著滑鼠；放開後從滑鼠的速度慢下來，同時回到直立。
//
// 除了按住物品的那一刻，角度和速度都是連續的：每一段動作都從上一段的速度接下去，不會突然跳或停。

/** 平常的轉速（弧度／秒），和遊戲裡的掉落物相同，約 6.3 秒一圈。 */
export const CRUISE = 1;
/** 放開後每過這麼多秒，和平常轉速的差距剩下約三分之一。 */
const SLOWING = 0.8;
/** 左右、上下最快的轉速（弧度／秒）。再快的話每格轉太多，看起來會像倒轉。 */
const FASTEST = [8 * Math.PI, 8];
/** 放開前多久以內（毫秒）的移動才算速度，所以停住再放開不會甩出去。 */
const RECENT = 60;

/** 回到定點的快慢（每秒）：先用第二個數字煞車，再用第一個數字靠近。 */
type Pace = [approach: number, brake: number];
/** 放開後回到直立，約 4 秒。 */
const UPRIGHT: Pace = [0.85, 4];
/** 按兩下或用鍵盤轉到指定的角度，約 2 秒。 */
const GLIDE: Pace = [2.5, 5];

/** 上下轉到這個角度以內完全跟著滑鼠；再過去越來越重，最多到 `EASY + ROOM`，不會翻過去，也不會突然卡住。 */
const EASY = 0.7;
const ROOM = 0.7;
const bend = (lean: number) => {
  const over = Math.abs(lean) - EASY;
  return over <= 0 ? lean : Math.sign(lean) * (EASY + ROOM * Math.tanh(over / ROOM));
};

const limit = (value: number, most: number) => Math.max(-most, Math.min(most, value));

/** 距離定點 `offset`、速度 `speed`，過了 `seconds` 秒之後的距離和速度。 */
function settle(offset: number, speed: number, [approach, brake]: Pace, seconds: number): [offset: number, speed: number] {
  const slow = (speed + brake * offset) / (brake - approach);
  const [a, b] = [slow * Math.exp(-approach * seconds), (offset - slow) * Math.exp(-brake * seconds)];
  return [a + b, -approach * a - brake * b];
}

export class Spin {
  /** 會不會自己轉。使用者關掉 Windows 的動畫效果時不轉，拖曳放開馬上停，指定的角度直接到。 */
  moving = true;
  yaw = 0;
  /** 滑鼠上下拉了多少；畫出來的角度是 `pitch`。 */
  #lean = 0;
  /** `yaw` 和 `#lean` 的速度（弧度／秒）。 */
  #speed = [CRUISE, 0];
  /** 正要轉過去的角度；到了就清掉，恢復平常的旋轉。 */
  #goal: [yaw: number, lean: number] | null = null;
  /** 拖曳中最近的位置：時間（毫秒）、`yaw` 和 `#lean`。沒有在拖曳時是 `null`。 */
  #trail: { time: number; at: [yaw: number, lean: number] }[] | null = null;

  get pitch() { return bend(this.#lean); }

  /** 過了 `seconds` 秒。每一段都直接算出結果，所以和每秒畫幾格無關。 */
  advance(seconds: number) {
    if (this.#trail || !this.moving) return;
    if (this.#goal) {
      const [yaw, lean] = this.#goal;
      const [aside, turning] = settle(this.yaw - yaw, this.#speed[0], GLIDE, seconds);
      const [above, tilting] = settle(this.#lean - lean, this.#speed[1], GLIDE, seconds);
      [this.yaw, this.#lean, this.#speed] = [yaw + aside, lean + above, [turning, tilting]];
      // 差不到半度、幾乎停住時就算到了，從現在的速度接著轉。
      if (Math.hypot(aside, above) < 0.008 && Math.hypot(turning, tilting) < 0.03) this.#goal = null;
      return;
    }
    const extra = this.#speed[0] - CRUISE;
    const left = Math.exp(-seconds / SLOWING);
    this.yaw = (this.yaw + CRUISE * seconds + extra * SLOWING * (1 - left)) % (2 * Math.PI);
    const [lean, tilting] = settle(this.#lean, this.#speed[1], UPRIGHT, seconds);
    [this.#lean, this.#speed] = [lean, [CRUISE + extra * left, tilting]];
  }

  /** 轉回正面，走比較近的那一邊。 */
  home() {
    this.#head(Math.round(this.yaw / (2 * Math.PI)) * 2 * Math.PI, 0);
  }

  /** 再轉一點。連續按的時候從還沒轉到的角度往上加。 */
  nudge(yaw: number, pitch: number) {
    const [fromYaw, fromLean] = this.#goal ?? [this.yaw, this.#lean];
    this.#head(fromYaw + yaw, limit(fromLean + pitch, EASY + 2 * ROOM));
  }

  #head(yaw: number, lean: number) {
    if (this.moving) this.#goal = [yaw, lean];
    else [this.yaw, this.#lean] = [yaw, lean];
  }

  /** 按住物品。`time` 是事件的時間（毫秒）。 */
  grab(time: number) {
    this.#goal = null;
    this.#trail = [{ time, at: [this.yaw, this.#lean] }];
  }

  /** 拖曳時又轉了多少。 */
  drag(yaw: number, pitch: number, time: number) {
    if (!this.#trail) return;
    this.yaw += yaw;
    this.#lean = limit(this.#lean + pitch, EASY + 2.5 * ROOM);
    this.#trail.push({ time, at: [this.yaw, this.#lean] });
    this.#forget(time);
  }

  /** 只留最近的位置，加上之前的最後一點當作起點。 */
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
    const seconds = limit(Math.max(time - from.time, 16), RECENT) / 1000;
    this.#speed = to.at.map((now, i) => limit((now - from.at[i]) / seconds, FASTEST[i]));
    this.#trail = null;
  }
}
