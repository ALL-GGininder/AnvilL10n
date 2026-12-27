// 中央的物品。平面物品用 WebGL2 擠出厚度，會慢慢旋轉，也可以拖曳；其他物品顯示一張貼圖當作替代圖示。
import { type Look, watchFocus } from "../../../api";
import { el, guiPixel, itemIcon } from "../../../kit";
import { compose, pictureUrl } from "../shared/picture";
import { Spin } from "./spin";

/** 物品的邊長（GUI 像素），和樣張相同。 */
const SIZE = 112;
/** 畫布比物品大多少倍，轉動時才不會被切掉；和 kit.css 的 `.kit-model` 相同。 */
const ROOM = 1.5;
/** 視窗失去焦點多久後停止繪圖。 */
const REST = 1000;
/** 顯示卡重設後多久再試一次 3D。 */
const RETRY = 2000;

const VERTEX = `#version 300 es
uniform mat3 turn;
in vec3 place; in vec2 at; in float light;
out vec2 uv; out vec2 spot; out float shade;
void main() {
  vec3 p = turn * place;
  gl_Position = vec4(p.xy * ${(2 / ROOM).toFixed(6)}, -p.z * 0.5, 1.0);
  uv = at; spot = vec2(place.x + 0.5, 0.5 - place.y); shade = light;
}`;
/** 流光的大小（貼圖寬 256 個 GUI 像素）、濃度和混色，都和 `kit-glint` 相同。 */
const FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D picture; uniform sampler2D glint;
uniform float strength; uniform vec2 shift;
in vec2 uv; in vec2 spot; in float shade;
out vec4 color;
void main() {
  vec4 base = texture(picture, uv);
  if (base.a < 0.1) discard;
  vec3 light = texture(glint, spot * ${(SIZE / 256).toFixed(6)} + shift).rgb * strength;
  vec3 mixed = 1.0 - (1.0 - base.rgb * shade) * (1.0 - light);
  color = vec4(mixed * base.a, base.a);
}`;

/** 每個頂點：位置 3、貼圖座標 2、亮度 1。 */
export function extrude(alpha: (x: number, y: number) => boolean, size: number): Float32Array<ArrayBuffer> {
  const out: number[] = [];
  const half = 1 / 32;
  const quad = (corners: number[][], at: number[][], light: number) => {
    for (const i of [0, 1, 2, 0, 2, 3]) out.push(...corners[i], ...at[i], light);
  };
  const all = [[0, 0], [0, 1], [1, 1], [1, 0]];
  const face = (z: number) => all.map(([u, v]) => [u - 0.5, 0.5 - v, z]);
  quad(face(half), all, 1);
  quad(face(-half).reverse(), [...all].reverse(), 1);
  // 每個有顏色的點，旁邊是透明的就補一片側面，顏色取那個點的正中間。
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      if (!alpha(x, y)) continue;
      const [left, right, top, bottom] = [x / size - 0.5, (x + 1) / size - 0.5, 0.5 - y / size, 0.5 - (y + 1) / size];
      const at = Array(4).fill([(x + 0.5) / size, (y + 0.5) / size]);
      if (!alpha(x - 1, y)) quad([[left, top, -half], [left, bottom, -half], [left, bottom, half], [left, top, half]], at, 0.7);
      if (!alpha(x + 1, y)) quad([[right, top, half], [right, bottom, half], [right, bottom, -half], [right, top, -half]], at, 0.7);
      if (!alpha(x, y - 1)) quad([[left, top, -half], [left, top, half], [right, top, half], [right, top, -half]], at, 0.9);
      if (!alpha(x, y + 1)) quad([[left, bottom, half], [left, bottom, -half], [right, bottom, -half], [right, bottom, half]], at, 0.55);
    }
  }
  return new Float32Array(out);
}

/** 先左右轉再上下轉。直欄在前。 */
export function turning(yaw: number, pitch: number): number[] {
  const [cy, sy, cp, sp] = [Math.cos(yaw), Math.sin(yaw), Math.cos(pitch), Math.sin(pitch)];
  return [cy, sp * sy, -cp * sy, 0, cp, sp, sy, -sp * cy, cp * cy];
}

export interface ModelControl extends HTMLDivElement {
  /** 換物品。`version` 是貼圖來自哪個遊戲版本；`look` 是 `null` 時顯示「？」。 */
  show(look: Look | null, version: string, label: string): Promise<void>;
  setGlint(on: boolean): void;
}

class Stage {
  /** 畫了幾次；和現在的角度一起寫在畫布的 `data-` 上，給測試看。 */
  frames = 0;
  readonly canvas = el("canvas");
  glint = false;
  #spin: Spin;
  /** 使用者在 Windows 關掉動畫效果時，物品和流光都不動。 */
  #calm = matchMedia("(prefers-reduced-motion: reduce)");
  #gl: WebGL2RenderingContext;
  #count = 0;
  #program: WebGLProgram;
  #frame = 0;
  #awake = true;
  #visible = true;
  #clock = 0;
  #last = 0;
  /** 顯示卡重設後這一份就不能用了，要一起拿掉在視窗上監聽的事。 */
  #end = new AbortController();

  constructor(spin: Spin, lost: () => void) {
    this.#spin = spin;
    const gl = this.canvas.getContext("webgl2", { antialias: true, premultipliedAlpha: true });
    if (!gl) throw new Error("這台電腦不能用 WebGL2");
    this.#gl = gl;
    this.canvas.addEventListener("webglcontextlost", () => {
      this.#end.abort();
      lost();
    });
    const program = (this.#program = gl.createProgram());
    for (const [kind, source] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, FRAGMENT]] as const) {
      const shader = gl.createShader(kind)!;
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) ?? "WebGL 程式不能用");
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    let offset = 0;
    for (const [name, size] of [["place", 3], ["at", 2], ["light", 1]] as const) {
      const place = gl.getAttribLocation(program, name);
      gl.enableVertexAttribArray(place);
      gl.vertexAttribPointer(place, size, gl.FLOAT, false, 24, offset * 4);
      offset += size;
    }
    gl.uniform1i(this.#at("glint"), 1);
    gl.enable(gl.DEPTH_TEST);
    gl.enable(gl.CULL_FACE);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    this.#texture(0, null, gl.NEAREST);
    this.#texture(1, null, gl.LINEAR);
    this.#watch();
  }

  #at(name: string) { return this.#gl.getUniformLocation(this.#program, name); }

  #texture(unit: number, image: TexImageSource | null, filter?: number) {
    const gl = this.#gl;
    gl.activeTexture(gl.TEXTURE0 + unit);
    if (filter !== undefined) {
      gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
      // 物品的貼圖不能重複，否則邊緣會多出一條線，顏色來自另一邊；流光要重複。
      const wrap = unit === 0 ? gl.CLAMP_TO_EDGE : gl.REPEAT;
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, wrap);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, wrap);
    }
    if (image) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
    else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
  }

  /** 流光的圖在主題的樣式變數裡，原版與內建風格都有。 */
  async loadGlint() {
    const found = /url\((["']?)(.*?)\1\)/.exec(getComputedStyle(document.documentElement).getPropertyValue("--u-glint"));
    if (!found) return;
    const image = new Image();
    image.src = found[2];
    await image.decode();
    this.#texture(1, image);
    this.redraw();
  }

  setPicture(picture: HTMLCanvasElement) {
    const gl = this.#gl;
    const { width: size } = picture;
    const { data } = picture.getContext("2d")!.getImageData(0, 0, size, size);
    const solid = (x: number, y: number) => x >= 0 && y >= 0 && x < size && y < size && data[(y * size + x) * 4 + 3] >= 26;
    const points = extrude(solid, size);
    this.#count = points.length / 6;
    gl.bufferData(gl.ARRAY_BUFFER, points, gl.STATIC_DRAW);
    this.#texture(0, picture);
    this.redraw();
  }

  /** 沒有焦點、看不見時停止，回來再繼續。 */
  #watch() {
    let rest: ReturnType<typeof setTimeout> | undefined;
    const sleep = () => {
      clearTimeout(rest);
      rest = setTimeout(() => { this.#awake = false; }, REST);
    };
    const wake = () => {
      clearTimeout(rest);
      this.#awake = true;
      this.redraw();
    };
    const { signal } = this.#end;
    const calm = () => {
      this.#spin.moving = !this.#calm.matches;
      this.redraw();
    };
    calm();
    this.#calm.addEventListener("change", calm, { signal });
    addEventListener("blur", sleep, { signal });
    addEventListener("focus", wake, { signal });
    void watchFocus((focused) => (focused ? wake() : sleep()))
      // 還沒開始監聽，顯示卡就重設了：要馬上取消，不會再有 abort。
      .then((stop) => (signal.aborted ? stop() : signal.addEventListener("abort", stop))).catch(() => {});
    document.addEventListener("visibilitychange", () => (document.hidden ? sleep() : wake()), { signal });
    const seen = new IntersectionObserver((entries) => {
      this.#visible = entries.at(-1)!.isIntersecting;
      this.redraw();
    });
    seen.observe(this.canvas);
    // 視窗大小或倍率改變時，畫布的點數也要跟著改。
    const sized = new ResizeObserver(() => this.#draw());
    sized.observe(this.canvas);
    signal.addEventListener("abort", () => {
      seen.disconnect();
      sized.disconnect();
      cancelAnimationFrame(this.#frame);
    });
  }

  /** 內容變了：排一次重畫。會動的時候本來就一直在畫。 */
  redraw() {
    // 顯示卡重設後這一份還在畫的話，會和新的一份一起推進同一個角度，轉成兩倍快。
    if (this.#frame || !this.#visible || this.#end.signal.aborted) return;
    this.#frame = requestAnimationFrame((now) => {
      this.#frame = 0;
      // 停下來的時間不算，回來時才會從原來的地方接下去。
      const passed = now - this.#last;
      if (passed < 200) {
        this.#clock += passed;
        this.#spin.advance(passed / 1000);
      }
      this.#last = now;
      this.#draw();
      if (this.#awake && this.#spin.moving) this.redraw();
    });
  }

  #draw() {
    if (this.#count === 0) return;
    const { canvas } = this;
    const gl = this.#gl;
    const size = Math.round(canvas.clientWidth * devicePixelRatio);
    if (size === 0) return;
    if (canvas.width !== size) canvas.width = canvas.height = size;
    const time = this.#clock / 1000;
    const { yaw, pitch } = this.#spin;
    gl.viewport(0, 0, size, size);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.uniformMatrix3fv(this.#at("turn"), false, turning(yaw, pitch));
    gl.uniform1f(this.#at("strength"), this.glint ? 0.5 : 0);
    // 兩個方向的週期照遊戲：27.5 秒與 7.5 秒。
    gl.uniform2f(this.#at("shift"), -(time / 27.5) % 1, (time / 7.5) % 1);
    gl.drawArrays(gl.TRIANGLES, 0, this.#count);
    this.frames++;
    canvas.dataset.frames = String(this.frames);
    canvas.dataset.yaw = yaw.toFixed(4);
    canvas.dataset.pitch = pitch.toFixed(4);
  }
}

export function itemModel(): ModelControl {
  let stage: Stage | null = null;
  // 換物品或顯示卡重設時，都從同一個角度接下去。
  const spin = new Spin();
  let usable = true;
  let glint = false;
  let turn = 0;
  let redo = () => {};
  let pictured = false;
  const node = el("div") as ModelControl;

  const icon = (url: string | null) => {
    pictured = url !== null;
    node.className = "";
    node.removeAttribute("tabindex");
    node.replaceChildren(itemIcon(url, { size: SIZE, glint }));
  };
  const flat = (picture: HTMLCanvasElement, label: string) => {
    if (!stage) {
      stage = new Stage(spin, () => {
        // 先顯示貼圖，等顯示卡恢復後再試。
        [usable, stage] = [false, null];
        redo();
        setTimeout(() => { usable = true; redo(); }, RETRY);
      });
      void stage.loadGlint().catch(() => {});
    }
    stage.glint = glint;
    stage.setPicture(picture);
    node.className = "kit-item kit-model";
    node.style.setProperty("--size", String(SIZE));
    node.tabIndex = 0;
    node.ariaLabel = `${label}，拖曳或用方向鍵旋轉`;
    node.title = "拖曳可以旋轉，按兩下轉回正面";
    node.replaceChildren(stage.canvas);
  };

  const home = () => {
    spin.home();
    stage?.redraw();
  };
  // 介面材質換了，流光也要換。
  addEventListener("gamechange", () => void stage?.loadGlint().catch(() => {}));
  node.setAttribute("role", "img");
  node.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || !event.isPrimary || !stage || !node.classList.contains("kit-model")) return;
    node.setPointerCapture(event.pointerId);
    let [x, y] = [event.clientX, event.clientY];
    // 橫跨物品一次轉半圈。
    const speed = Math.PI / (SIZE * guiPixel());
    const ended = new AbortController();
    const { signal } = ended;
    spin.grab(event.timeStamp);
    node.addEventListener("pointermove", (moved) => {
      spin.drag((moved.clientX - x) * speed, (moved.clientY - y) * speed, moved.timeStamp);
      [x, y] = [moved.clientX, moved.clientY];
      stage?.redraw();
    }, { signal });
    for (const name of ["pointerup", "pointercancel"] as const) {
      node.addEventListener(name, (last) => {
        ended.abort();
        spin.release(last.timeStamp);
        stage?.redraw();
      }, { signal });
    }
  });
  node.addEventListener("dblclick", home);
  node.addEventListener("keydown", (event) => {
    const step = { ArrowLeft: [-0.2, 0], ArrowRight: [0.2, 0], ArrowUp: [0, -0.2], ArrowDown: [0, 0.2] }[event.key];
    if (!stage || (!step && event.key !== "Home")) return;
    event.preventDefault();
    if (!step) return home();
    spin.nudge(step[0], step[1]);
    stage.redraw();
  });

  return Object.assign(node, {
    async show(look: Look | null, version: string, label: string) {
      const mine = ++turn;
      redo = () => void node.show(look, version, label);
      const picture = look?.flat && usable ? await compose(look, version) : null;
      const url = picture || !look ? null : await pictureUrl(look, version);
      // 等圖的時候又換了物品。
      if (mine !== turn) return;
      node.ariaLabel = label;
      node.title = "";
      if (!picture) return icon(url);
      try {
        flat(picture, label);
      } catch {
        icon(await pictureUrl(look!, version));
      }
    },
    setGlint(on: boolean) {
      if (on === glint) return;
      glint = on;
      if (pictured) node.querySelector("b.kit-item")?.classList.toggle("kit-glint", on);
      if (stage) {
        stage.glint = on;
        stage.redraw();
      }
    },
  });
}
