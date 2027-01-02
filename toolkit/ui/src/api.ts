// 和 Rust 之間的唯一通道。型別照 crates/core/src/item/mod.rs 與 data.rs，兩邊一起改。
import { type Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

/** 主程式問可不可以關閉視窗時的回答；`false` 是還在處理，先不要關。只有 `unsaved.ts` 使用。 */
export const answerClose = (close: boolean): Promise<void> => invoke("answer_close", { close });

export type Operation = "add_value" | "add_multiplied_base" | "add_multiplied_total";
export type Slot =
  | "any" | "hand" | "mainhand" | "offhand" | "armor"
  | "head" | "chest" | "legs" | "feet" | "body" | "saddle";

export interface Text {
  text: string;
  color?: string;
  bold?: boolean;
  italic?: boolean;
  underlined?: boolean;
  strikethrough?: boolean;
  obfuscated?: boolean;
  extra?: Text[];
}

export interface AttributeModifier {
  attribute: string;
  amount: number;
  operation: Operation;
  slot?: Slot;
  id?: string;
  /** 只有 1.20.5～1.20.6 的指令有，匯入時保留原文用。 */
  name?: string;
}

/** 物品中介格式（計畫 5.2）。沒有填的欄位代表「照原版」。 */
export interface Item {
  id: string;
  count?: number;
  custom_name?: Text;
  lore?: Text[];
  enchantments?: Record<string, number>;
  base_stats?: { attack_damage?: number; attack_speed?: number };
  attributes?: AttributeModifier[];
  max_damage?: number;
  damage?: number;
  unbreakable?: boolean;
  max_stack_size?: number;
  custom_model_data?: { floats?: number[]; flags?: boolean[]; strings?: string[]; colors?: number[] };
  glint?: boolean;
  hide_tooltip?: boolean;
  hidden?: string[];
  /** 元件 ID → SNBT 原文；`null` 代表移除這個元件。 */
  extra?: Record<string, string | null>;
}

export interface Notice { field: string; code: string; message: string }
export interface FieldError { field: string; message: string }
/** `more` 是同時找到的其他問題，照位置排列。 */
export interface ParseError { position: number | null; message: string; more?: { position: number; message: string }[] }

export interface Built {
  command: string;
  argument: string;
  /** 實體寫法；數量超過 99 時是空字串。 */
  stack_snbt: string;
  length_utf16: number;
  warnings: Notice[];
}

/** `selector` 是指令裡的對象；只匯入物品參數時沒有。 */
export interface Parsed { item: Item; selector?: string; warnings: Notice[] }

export interface VersionInfo {
  version: string;
  syntax: string;
  /** `verified` 標「已驗證」，`inferred` 標「推定」。 */
  support: "verified" | "inferred";
}

export interface AppInfo {
  version: string;
  home: string;
  game: { found: { version: string } } | { missing: { reason: string } };
  /** 設定檔有讀不懂的地方時的說明。 */
  settings_problem?: string | null;
}

export const appInfo = () => invoke<AppInfo>("app_info");
export const versions = () => invoke<VersionInfo[]>("versions");

/** 失敗時丟出 `FieldError[]`。 */
export const buildItem = (item: Item, version: string, options?: { selector: string }) =>
  invoke<Built>("build_item", { item, version, options });

/** 失敗時丟出 `ParseError`。 */
export const parseItem = (command: string, version: string) => invoke<Parsed>("parse_item", { command, version });

// ---------- 存檔（P4-U1） ----------

export type SaveKind = "item" | "villager" | "spawner";
/** 給誰與座標；沒有用到的不會有。 */
export interface Places { selector?: string; position?: string }
export interface SaveDraft<T> { name: string; version: string; places: Places; form: string; value: T }
export interface Saved<T> extends SaveDraft<T> { format: number; kind: SaveKind; /** UTC。 */ saved_at: string }
/** 清單的一列。`file` 在開啟、改名、刪除時交回去；`problem` 是不能開啟的原因。 */
export interface SavedRow { file: string; name: string; path: string; version: string | null; saved_at: string | null; problem: string | null }
/** `exists` 是已經有同名的存檔，`name` 是它的名稱。 */
export type LibraryError = { kind: "exists"; name: string } | { kind: "failed"; message: string };

export const listSaves = (kind: SaveKind) => invoke<SavedRow[]>("library_list", { kind });
export const loadSave = <T>(kind: SaveKind, file: string) => invoke<Saved<T>>("library_load", { kind, file });
/** 回傳檔名；失敗時丟出 `LibraryError`。 */
export const storeSave = <T>(kind: SaveKind, draft: SaveDraft<T>, replace: boolean) => invoke<string>("library_save", { kind, draft, replace });
export const renameSave = (kind: SaveKind, file: string, name: string, replace: boolean) => invoke<string>("library_rename", { kind, file, name, replace });
/** 移到資源回收筒。 */
export const deleteSave = (kind: SaveKind, file: string) => invoke<void>("library_delete", { kind, file });

// ---------- 物品產生器（T2） ----------

/** 物品的貼圖，由下往上疊。`flat` 是平面物品，可以擠出厚度。 */
export interface Look { layers: { texture: string; tint?: number }[]; flat: boolean }

/** 說明框裡一段相同樣式的字。 */
export interface Span {
  text: string;
  color: string;
  bold?: boolean;
  italic?: boolean;
  underlined?: boolean;
  strikethrough?: boolean;
  obfuscated?: boolean;
}

/** `missing` 是遊戲會顯示、但這裡畫不出來的內容。 */
export interface Tooltip { lines: Span[][]; missing?: string; glint: boolean }

/** 有錯誤時 `built` 是 `null`。 */
export interface Preview { built: Built | null; errors: FieldError[]; tooltip: Tooltip }

export interface Enchantment { id: string; name: string; max_level: number; curse: boolean; exclusive: string[] }

export interface Catalog {
  enchantments: Enchantment[];
  attributes: { id: string; name: string }[];
  /** 譯名與圖示來自哪個遊戲版本。`missing` 時不能用中文搜尋；`game` 是有沒有找到遊戲。 */
  source: { game: { version: string; /** 圖示能不能也用這個版本；它的檔案可能還沒下載完。 */ pictures: boolean } } | { missing: { reason: string; game: boolean } };
}

export interface Found { total: number; approximate: boolean; items: { id: string; name: string | null; look: Look }[] }

/**
 * 視窗得到或失去焦點時呼叫，一開始也會呼叫一次。
 * 網頁自己的 `document.hasFocus()` 不準：視窗沒有焦點時，WebView2 仍然可能回答有。
 * Tauri 的 `isFocused()` 也不準：焦點移進 WebView2 之後，視窗在最前面仍然可能回答沒有。
 */
export async function watchFocus(change: (focused: boolean) => void): Promise<() => void> {
  let told = false;
  const stop = await getCurrentWindow().onFocusChanged(({ payload }) => {
    told = true;
    change(payload);
  });
  const focused = await invoke<boolean>("in_front");
  // 等回答的時候又變了，事件比較新。
  if (!told) change(focused);
  return stop;
}

/**
 * 視窗縮小和還原時呼叫。縮小時網頁的 `document.visibilityState` 仍然是 `visible`，
 * 但 Windows 會把大小報成 0×0。
 */
export async function watchMinimized(change: (minimized: boolean) => void): Promise<() => void> {
  return getCurrentWindow().onResized(({ payload: { width, height } }) => change(width === 0 && height === 0));
}

/** 一個物品的原版數值。 */
export interface Description {
  id: string;
  name?: string;
  max_stack_size: number;
  max_damage?: number;
  base_stats?: { attack_damage?: number; attack_speed?: number };
  attributes?: (AttributeModifier & { hidden?: boolean })[];
  /** 原版可以加的附魔。 */
  enchantments: { id: string }[];
  look: Look;
}

/** 指令和說明框一次算好，兩邊才會一致。 */
export const previewItem = (item: Item, version: string, selector: string) =>
  invoke<Preview>("preview_item", { item, version, options: { selector } });
export const itemCatalog = (version: string) => invoke<Catalog>("item_catalog", { version });
/** 失敗時丟出原因。 */
export const searchItems = (query: string, version: string, limit: number) => invoke<Found>("search_items", { query, version, limit });
/** 沒有這個物品時丟出 `{ message }`。 */
/** 這個物品最好的一組附魔：ID → 等級。互斥時照設定裡的順序選；附魔書是空的。 */
export const bestEnchantments = (id: string, version: string) => invoke<Record<string, number>>("best_enchantments", { id, version });

/** 不能並存的附魔。 */
export interface EnchantGroup { label: string; enchantments: { id: string; name: string }[] }
/** `groups` 照使用者排的順序，`default` 是預設的先後。 */
export const enchantGroups = () => invoke<{ groups: EnchantGroup[]; default: string[] }>("enchant_groups");

export async function describeItem(id: string, version: string): Promise<Description> {
  const { description, look } = await invoke<{ description: Omit<Description, "look">; look: Look }>("describe_item", { id, version });
  return { ...description, look };
}

// ---------- 村民商人與生怪磚（T4） ----------
//
// 型別照 crates/core/src/entity/mod.rs。沒有填的欄位代表「照原版」。

export interface Trade {
  buy: Item;
  buy_b?: Item;
  sell: Item;
  /** 不填是不限次數。 */
  max_uses?: number;
  xp?: number;
  no_reward?: boolean;
  price_multiplier?: number;
}

export interface Villager {
  kind?: "villager" | "wandering_trader";
  name?: Text;
  name_visible?: boolean;
  profession?: string;
  biome?: string;
  level?: number;
  trades?: Trade[];
  facing?: number;
  no_ai?: boolean;
  silent?: boolean;
  invulnerable?: boolean;
  extra?: Record<string, string>;
}

export type EquipSlot = "mainhand" | "offhand" | "head" | "chest" | "legs" | "feet";

/** `duration` 的單位是 tick，不填是永久。 */
export interface Effect { id: string; level?: number; duration?: number; hide_particles?: boolean }

export interface Mob {
  id: string;
  weight?: number;
  name?: Text;
  name_visible?: boolean;
  health?: number;
  attributes?: Record<string, number>;
  equipment?: Partial<Record<EquipSlot, Item>>;
  drop_chances?: Partial<Record<EquipSlot, number>>;
  effects?: Effect[];
  baby?: boolean;
  no_ai?: boolean;
  silent?: boolean;
  invulnerable?: boolean;
  glowing?: boolean;
  persistent?: boolean;
  extra?: Record<string, string>;
}

export interface Light { block_min?: number; block_max?: number; sky_min?: number; sky_max?: number }

/** 時間的單位是 tick，20 是 1 秒。 */
export interface Spawner {
  mobs: Mob[];
  delay?: number;
  min_delay?: number;
  max_delay?: number;
  count?: number;
  range?: number;
  max_nearby?: number;
  player_range?: number;
  light?: Light;
  extra?: Record<string, string>;
}

export interface EntityOptions { position: string; selector: string }
/** 召喚或放置、給予、只有 NBT。 */
export interface EntityBuilt { command: string; give: string; nbt: string; length_utf16: number; warnings: Notice[] }
/** 有錯誤時 `built` 是 `null`。 */
export interface EntityPreview { built: EntityBuilt | null; errors: FieldError[] }
export interface ParsedEntity<T> { value: T; position?: string; selector?: string; warnings: Notice[] }

export interface Named { id: string; name?: string }
export interface EntityCatalog { professions: Named[]; biomes: Named[]; effects: Named[] }
/** `weapon` 是原版一定會拿的武器，`baby` 是有沒有幼年。 */
export interface MobDescription { id: string; name: string | null; look: Look; weapon?: string; baby: boolean }

export const previewVillager = (value: Villager, version: string, options: EntityOptions) =>
  invoke<EntityPreview>("preview_villager", { value, version, options });
export const previewSpawner = (value: Spawner, version: string, options: EntityOptions) =>
  invoke<EntityPreview>("preview_spawner", { value, version, options });
/** 失敗時丟出 `ParseError`。 */
export const parseVillager = (command: string, version: string) => invoke<ParsedEntity<Villager>>("parse_villager", { command, version });
export const parseSpawner = (command: string, version: string) => invoke<ParsedEntity<Spawner>>("parse_spawner", { command, version });
export const entityCatalog = (version: string) => invoke<EntityCatalog>("entity_catalog", { version });
/** `query` 是空的時候列出全部。失敗時丟出原因。 */
export const searchMobs = (query: string, version: string, limit: number) => invoke<Found>("search_mobs", { query, version, limit });
export const describeMob = (id: string, version: string) => invoke<MobDescription>("describe_mob", { id, version });

// ---------- 地圖翻譯（J1） ----------

export interface ComponentStatus {
  /** `broken`：裝了但不能用，要重新安裝。 */
  state: "missing" | "installing" | "ready" | "broken";
  /** 主程式固定要用的版本，以及下載大小（位元組）。 */
  version: string;
  /** 已經裝過的前一版；有的話是更新，不是第一次安裝。 */
  previous?: string | null;
  size: number;
  /** 發佈的檔名與網頁；測試版是空字串。 */
  file: string;
  page: string;
  /** 測試版從本機的 zip 或資料夾安裝；發佈版可以下載，或選自己下載的那個 zip。 */
  sources: ("download" | "zip" | "folder")[];
  /** 安裝中：正在做什麼。`missing`、`broken`：上次失敗或不能用的原因與下一步。 */
  message?: string;
  percent?: number;
}

/** 固定的錯誤代碼（介面規格第 3 節）。句子可能會改，程式只看代碼。 */
export type ErrorCode = "workspace_exists" | "workspace_changed";

/** 元件的錯誤。`tool` 是工具說明的原因，可以再試；`component` 是元件沒有安裝、當掉或啟動失敗。 */
export interface ComponentError {
  kind: "tool" | "component";
  message: string;
  /** 大多數錯誤沒有。`workspace` 是和它有關的工作區。 */
  code?: ErrorCode;
  workspace?: string;
}

export interface Settings {
  /** 使用者指定的遊戲資料夾；`null` 是自動尋找。 */
  game_folder: string | null;
  workspaces: string;
  /** 介面大小；`null` 是自動，依視窗大小決定。 */
  scale: 2 | 4 | null;
  table_font: "system" | "game";
  /** 一鍵最高附魔遇到互斥時的先後；`null` 是預設。 */
  enchant_order: string[] | null;
  /** 看過「使用 Agent 時文字會送到哪裡」。 */
  privacy_read: boolean;
  /** 看過「在這裡翻譯時，由你的 Claude Code 送出文字」。 */
  agent_read: boolean;
}

export interface PickOptions {
  kind: "open" | "save" | "folder";
  title: string;
  /** 存檔時預設的檔名。 */
  name?: string;
  /** 副檔名，不含點，例如 `["zip"]`。 */
  extensions?: string[];
}

export const componentStatus = () => invoke<ComponentStatus>("component_status");
/** `path` 是本機的元件 zip 或資料夾，`null` 是下載。裝好才回來，失敗時丟出原因；進度用 `componentStatus` 查。 */
export const installComponent = (path: string | null) => invoke<void>("component_install", { path });
/** 呼叫元件的工具（介面規格第 3 節），需要時會先啟動元件。失敗時丟出 `ComponentError`。 */
export const callComponent = <T>(tool: string, args: object = {}, kind: Kind = "map") => invoke<T>("component_call", { kind, tool, args });

export const getSettings = () => invoke<Settings>("get_settings");
/** 只改有給的欄位。不能用時丟出原因，設定不變。 */
export const changeSettings = (changes: Partial<Settings>) => invoke<Settings>("change_settings", { changes });
/** 開啟 Windows 的選擇視窗；取消時是 `null`。 */
export const pickPath = (options: PickOptions) => invoke<string | null>("pick_path", { options });
/** 一次選好幾個檔案；取消時是空的。 */
export const pickFiles = (title: string, extensions: string[]) => invoke<string[]>("pick_files", { title, extensions });
/** 在檔案總管裡顯示。 */
export const showInFolder = (path: string) => invoke<void>("show_in_folder", { path });

/** `moved`：主程式的位置和上次複製設定時不同，Agent 會連不上。 */
/** `prompts` 是接好之後貼進 Agent 對話的提示詞。 */
export const agentSetup = () => invoke<{ exe: string; moved: boolean; prompts: Record<Kind, string> }>("agent_setup");
/** 使用者複製了設定，記下主程式現在的位置。 */
export const agentCopied = () => invoke<void>("agent_copied");
// ---------- 在這裡叫 Claude Code 翻譯（P4-U3） ----------

/** 哪一種專案：地圖或模組。兩種各有自己的元件程序。 */
export type Kind = "map" | "mods";
/** 翻譯的一個階段。 */
export type AgentTask = "names" | "text";
/** `billing`：用訂閱的額度，或依用量另外收費；`null` 是沒有登入，或看 `problem`。 */
export interface AgentCheck { claude: boolean; install_page: string; billing: "subscription" | "metered" | null; problem: string | null; prompt: string }
/** 沒有開始的原因。 */
export type AgentRefusal = { kind: "unread" | "no_claude" | "logged_out" | "metered" } | { kind: "other"; message: string };
export type AgentOutcome =
  | { kind: "done" | "stopped" | "back" | "no_progress" }
  | { kind: "failed"; reason: "login" | "limit" | "offline" | "unsupported" | "model" | "crashed" | "silent" | "other"; message: string };
export interface AgentState {
  active: { kind: Kind; workspace: string; task: AgentTask; accepted: number; retrying: boolean } | null;
  last: { serial: number; kind: Kind; workspace: string; task: AgentTask; accepted: number; outcome: AgentOutcome } | null;
  /** 終端機開著時：在登入，或和 Claude 對話。 */
  terminal: { login: boolean; kind: Kind | null } | null;
}
export type TerminalScreen = { kind: "text"; text: string } | { kind: "ended" };

export const agentCheck = (kind: Kind) => invoke<AgentCheck>("agent_check", { kind });
/** 開始翻一個階段，馬上回來。不能開始時丟出 `AgentRefusal`。 */
export const startAgent = (kind: Kind, task: AgentTask, model: string | null, allowApiKey: boolean) => invoke<void>("agent_start", { kind, task, model, allowApiKey });
export const agentState = () => invoke<AgentState>("agent_state");
/** 等到程序都結束才回來。 */
export const stopAgent = () => invoke<void>("agent_stop");
/** `login` 時和哪一種專案無關。不能開始時丟出 `AgentRefusal`。 */
export const openTerminal = (options: { kind: Kind; login: boolean; columns: number; rows: number; model: string | null; allowApiKey: boolean; screen: Channel<TerminalScreen> }) => invoke<void>("terminal_open", { ...options });
export const writeTerminal = (text: string) => invoke<void>("terminal_write", { text });
export const resizeTerminal = (columns: number, rows: number) => invoke<void>("terminal_resize", { columns, rows });
export const closeTerminal = () => invoke<void>("terminal_close");

/** 主程式照 Agent 的方式啟動自己並呼叫一次工具。 */
export const testConnection = (server: "map" | "mods" | "items") => invoke<{ ok: boolean; message: string }>("test_connection", { server });

// ---------- 伺服器管理（P6） ----------

export type ServerCore = "vanilla" | "fabric" | "paper";
/** 保管程序說的狀態；`unknown` 是新版才有的。 */
export type ServerState = "starting" | "running" | "stopping" | "waiting" | "unknown";
export interface ServerStatus {
  state: ServerState;
  /** 這個狀態從什麼時候開始（1970 年起的秒數）。 */
  since: number;
  /** 關閉太久了，可以強制結束。 */
  stuck: boolean;
  players: string[];
  /** 正在備份，做到百分之幾。 */
  saving?: number;
  /** 備份後沒有確認自動存檔已經恢復。 */
  autosave_off?: boolean;
  /** 使用者或別的工具自己停下了自動存檔（`save-off`），還沒有打開。 */
  held?: boolean;
  /** 有幾份備份還沒放到雲端。 */
  not_in_cloud?: number;
  /** 玩家的清單改過幾次；變了就重讀。 */
  lists?: number;
  /** 這次執行記下了幾次死亡；變了就重讀。 */
  deaths?: number;
  /** 正在放上雲端。伺服器結束後還在放時，狀態是 `stopping`；這時再要求停止就不等了，下次再放。 */
  sending?: boolean;
  /** 等待重開時：什麼時候會重開（1970 年起的秒數）。 */
  again?: number;
  /** 關閉中，但是要求停止時還沒啟動完；啟動完才會真的開始關閉。 */
  starting?: boolean;
}
/** `kept` 有保管程序；`lost` 是保管程序不見了、Java 還在；`outside` 是世界正被別的程式使用；`unusable` 是設定讀不懂。 */
export type ServerCondition = "stopped" | "kept" | "lost" | "outside" | "unusable";
export interface ServerCard {
  id: string;
  name: string;
  version: string;
  core: ServerCore | null;
  condition: ServerCondition;
  status: ServerStatus | null;
  problem: string | null;
  /** 正在用的連接埠；設定檔讀不懂時是 `null`。 */
  port: number | null;
}
export interface ServerWish {
  core: ServerCore; name: string; version: string; memory_mb: number; folder: string | null;
  /** Paper：勾選過測試版、要送匿名統計。 */
  test_build: boolean; statistics: boolean;
  /** 沒有給就是每天備份到本機。 */
  backup?: Pick<BackupPlan, "to" | "cloud_folder">;
}
export type ServerStep = { step: "list" | "core" | "settings" } | { step: "jar" | "java"; done: number; total: number };
/** 沒有建立的原因。`name` 是填的內容要改。 */
export type ServerRefusal = { kind: "cancelled" } | { kind: "name" | "failed"; message: string };
export type ServerProblem =
  | { what: "folder"; path: string }
  | { what: "eula" | "missing_java" | "world_used" }
  | { what: "jar" | "place" | "world_broken"; reason: string }
  | { what: "no_java"; needs: number }
  | { what: "old_java"; found: number; needs: number }
  | { what: "port"; port: number }
  | { what: "world_newer"; world: string; server: string }
  | { what: "world_missing"; world: string }
  | { what: "player_file"; file: string; reason: string }
  | { what: "disk"; free: number }
  | { what: "memory"; asked_mb: number; total_mb: number };
/** 主控台的一行。拆不開的行沒有等級。 */
export interface ServerLine { number: number; level: "info" | "warn" | "error" | null; text: string }
/** 保管程序送來的。 */
export type ServerTell =
  | ({ is: "state" } & ServerStatus)
  | { is: "lines"; lines: ServerLine[] }
  | { is: "packs"; enabled: string[] }
  | { is: "answer"; id: number; error: string | null };
/** `run` 是這次執行的編號，重新連線時和 `openServer` 的 `after` 一起送回去。 */
export type ServerHeard = { run: string } | { told: ServerTell } | "gone";
export type ServerAsk = { do: "state" | "stop" | "backup" | "cancel_backup" | "restart"; id: number } | { do: "command"; id: number; text: string } | { do: "kill"; id: number; sure: boolean } | { do: "player"; id: number; act: PlayerAct }
  | { do: "packs"; id: number } | { do: "pack"; id: number; act: PackAct } | { do: "deliver"; id: number; command: string; version: string; to: string | null };
export type ServerTrouble = "eula" | "java" | "port" | "address" | "memory" | "heap" | "world_used" | "world_broken" | "world_newer" | "mods" | "pack" | "hung" | "unknown";
export interface ServerEvent {
  time: number;
  what: "refused" | "started" | "ready" | "stopped" | "cut_short" | "lost_ended" | "failed" | "crashed" | "killed" | "backed_up" | "backup_failed" | "restore_undone" | "records_reset" | "cloud_failed" | "act_failed" | "gave_up" | "unknown";
  detail?: string;
  trouble?: ServerTrouble;
  /** 模組不相容時，Fabric 說的是哪幾個；資料包壞掉時是檔名。 */
  mods?: string[];
}

export const serverList = () => invoke<ServerCard[]>("server_list");
/** 會連到 Mojang 看有哪些版本，所以按了「建立伺服器」才呼叫。 */
export interface ServerChoices {
  /** 可以建立的版本，新的在前。 */
  versions: string[];
  memory_mb: number;
  total_mb: number;
  command_blocks: string[];
  /** 各版本存的世界編號，用來比新舊。只有核對過的版本。 */
  data_versions: Record<string, number>;
}
export const serverChoices = () => invoke<ServerChoices>("server_choices");
/** 做好才回來，傳回編號。失敗時丟出 `ServerRefusal`。 */
export const createServer = (wish: ServerWish, progress: Channel<ServerStep>) => invoke<string>("server_create", { wish, progress });
export const cancelServer = () => invoke<void>("server_cancel");
/** 匯入現有的伺服器，不搬動也不修改。失敗時丟出 `ServerRefusal`。 */
export const adoptServer = (name: string, path: string) => invoke<string>("server_adopt", { name, path });
/** 只能由使用者按「我已閱讀並同意」時呼叫。 */
export const acceptEula = (id: string) => invoke<void>("server_accept_eula", { id });
/** 在瀏覽器開啟 Minecraft 的 EULA。 */
export const showEula = () => invoke<void>("server_show_eula");
export const checkServer = (id: string) => invoke<ServerProblem[]>("server_check", { id });
/** 下載伺服器需要的 Java。可以用 `cancelServer` 取消；失敗時丟出 `ServerRefusal`。 */
export const installServerJava = (id: string, progress: Channel<ServerDoing>) => invoke<void>("server_install_java", { id, progress });
/** 伺服器自己的檔案不見或壞掉時，照現在的版本重新下載；和 `installServerJava` 一樣可以取消。 */
export const downloadServerAgain = (id: string, progress: Channel<ServerDoing>) => invoke<void>("server_download_again", { id, progress });
export const startServer = (id: string) => invoke<void>("server_start", { id });
export const openServer = (id: string, run: string, after: number, out: Channel<ServerHeard>) => invoke<number>("server_open", { id, run, after, out });
export const askServer = (link: number, ask: ServerAsk) => invoke<void>("server_ask", { link, ask });
export const leaveServer = (link: number) => invoke<void>("server_leave", { link });
export const endLostServer = (id: string, sure: boolean) => invoke<void>("server_end_lost", { id, sure });
export const serverEvents = (id: string) => invoke<{ events: ServerEvent[]; last: string }>("server_events", { id });
export const serverPlace = (id: string) => invoke<{ lan: string | null; port: number; /** 白名單打開時裡面有幾個人。 */ allowed: number | null; files: string; /** 看起來放在會同步到雲端的資料夾裡。 */ synced: boolean }>("server_place", { id });
export const renameServer = (id: string, name: string) => invoke<void>("server_rename", { id, name });
/** 移到資源回收筒；檔案在別的位置時只從清單拿掉。 */
export const removeServer = (id: string) => invoke<void>("server_remove", { id });

export interface ServerField {
  key: string;
  name: string;
  note?: string;
  kind: "bool" | "number" | "choice" | "text" | "secret";
  min?: number;
  max?: number;
  choices?: { value: string; label: string }[];
  /** 清單以外的值也可以。 */
  open?: boolean;
  /** 每個世界各自一份。 */
  world?: boolean;
  danger?: boolean;
  port?: boolean;
}
/** AnvilKit 自己的設定，下次啟動才會用到。 */
export interface ServerMachine {
  memory_mb: number;
  /** `null` 是自動選。 */
  java: string | null;
  /** 什麼時候不讓電腦睡眠。 */
  awake: "off" | "players" | "running";
  /** 當掉後自動重開。 */
  restart: boolean;
}
export interface ServerSettings extends ServerMachine {
  groups: { title: string; fields: ServerField[] }[];
  /** 密碼不在裡面。 */
  values: Record<string, string>;
  /** 已經有設定的密碼。 */
  secrets: string[];
  others: string[];
  /** 存檔時還回去，才知道檔案有沒有在外面被改過。 */
  stamp: string;
  /** 執行中的伺服器正在用的值。 */
  running: Record<string, string>;
  total_mb: number;
  has_icon: boolean;
}
export type SettingsRefusal = { kind: "changed" } | { kind: "fields"; fields: Record<string, string> } | { kind: "failed"; message: string };
export interface BackupPlan {
  every: "off" | "hours" | "day" | "week" | "month";
  /** 每 N 小時、星期幾（0 是星期日）或幾號。 */
  number: number;
  at: string;
  keep: number;
  folder: string | null;
  to: "local" | "google" | "cloud_folder";
  cloud_folder: string | null;
}
export interface ServerBackup {
  file: string; world: string; version: string; core: ServerCore; time: number; manual: boolean; size: number;
  local: string | null; cloud: string | null;
  /** 檔案真的還在本機、在雲端。 */
  here: boolean; there: boolean;
  /** 沒有放進去的檔案和原因。 */
  skipped?: string[];
}
export interface ServerBackups { plan: BackupPlan; folder: string; synced: boolean; world: string; /** 使用中的世界放在伺服器的資料夾外面，不能直接還原。 */ outside: boolean; saved: ServerBackup[]; core: ServerCore; build: number | null; previous: { version: string; core: ServerCore; build: number | null } | null }
export type ServerDoing = ServerStep | { step: "backup" | "restore" | "import"; done: number; total: number };

export const serverSettings = (id: string) => invoke<ServerSettings>("server_settings", { id });
/** 失敗時丟出 `SettingsRefusal`。`stamp` 是 `null` 時不管外面的修改。 */
export const saveServerSettings = (id: string, changes: Record<string, string>, stamp: string | null) => invoke<void>("server_save_settings", { id, changes, stamp });
export const configureServer = (id: string, machine: ServerMachine) => invoke<void>("server_configure", { id, machine });
export const serverIcon = (id: string) => invoke<ArrayBuffer>("server_icon", { id });
export const serverPicture = (path: string) => invoke<ArrayBuffer>("server_picture", { path });
export const setServerIcon = (id: string, png: number[]) => invoke<void>("server_set_icon", { id, png });
export const serverBackups = (id: string) => invoke<ServerBackups>("server_backups", { id });
/** `bring`：從本機改成雲端時，舊的要不要一起放上去。 */
export const saveBackupPlan = (id: string, plan: BackupPlan, bring: boolean) => invoke<void>("server_backup_plan", { id, plan, bring });
/** 下面幾個都要等一段時間，可以用 `cancelServer` 取消；失敗時丟出 `ServerRefusal`。 */
export const backupServer = (id: string, progress: Channel<ServerDoing>) => invoke<string>("server_backup", { id, progress });
/** `world` 是畫面上說會換掉的世界；和現在使用的不同時不做。 */
export const restoreServer = (id: string, file: string, world: string, progress: Channel<ServerDoing>) => invoke<void>("server_restore", { id, file, world, progress });
export const upgradeServer = (id: string, version: string, testBuild: boolean, progress: Channel<ServerDoing>) => invoke<void>("server_upgrade", { id, version, testBuild, progress });
export const switchCore = (id: string, core: ServerCore, testBuild: boolean, statistics: boolean, progress: Channel<ServerDoing>) => invoke<void>("server_switch_core", { id, core, testBuild, statistics, progress });
export const updatePaper = (id: string, progress: Channel<ServerDoing>) => invoke<void>("server_update_paper", { id, progress });
export const goBackServer = (id: string, progress: Channel<ServerDoing>) => invoke<void>("server_go_back", { id, progress });
/** 可以換成哪些新的版本。會連到 Mojang。 */
export const newerVersions = (id: string) => invoke<string[]>("server_newer", { id });

/** 對玩家做的事。`until` 是 1970 年起的秒數，`null` 是一直封鎖。 */
export type PlayerAct =
  | { act: "allow" | "disallow" | "op" | "deop" | "pardon"; name: string }
  | { act: "ban"; name: string; reason: string; until: number | null }
  | { act: "ban_ip"; target: string; reason: string }
  | { act: "pardon_ip"; ip: string }
  | { act: "kick"; name: string; reason: string }
  | { act: "gate"; on: boolean }
  | { act: "level"; name: string; level: number; bypass: boolean };
export type PlayerActKind = Exclude<PlayerAct["act"], "gate"> | "gate_on" | "gate_off" | "deliver" | "unknown";
export interface PlayerEntry { name: string; level?: number; bypass?: boolean; reason?: string; until?: number }
export interface ServerPlayers {
  allowed: PlayerEntry[]; ops: PlayerEntry[]; banned: PlayerEntry[]; banned_ips: PlayerEntry[];
  /** 壞掉的項目；`index` 是 `null` 時整個檔案都讀不懂。 */
  broken: { file: string; index: number | null; who: string; reason: string }[];
  /** 下次啟動後才會送出的。 */
  pending: PlayerAct[];
  whitelist: boolean;
}
/** `here` 是在 AnvilKit 做的，否則是在遊戲裡或主控台。 */
export interface PlayerDone { time: number; act: PlayerActKind; who: string; here: boolean; problem?: string }

export const serverPlayers = (id: string) => invoke<ServerPlayers>("server_players", { id });
/** 停止時的動作（執行中用 `askServer`）。傳回 `false` 是下次啟動後才套用。 */
export const actOnPlayer = (id: string, act: PlayerAct) => invoke<boolean>("server_player_act", { id, act });
export const forgetPlayerAct = (id: string, act: PlayerAct) => invoke<void>("server_player_forget", { id, act });
export const serverHistory = (id: string) => invoke<PlayerDone[]>("server_history", { id });
/** 傳回原檔的副本在哪裡。`remove` 是 `null` 時整個檔案換成空的。 */
export const repairPlayers = (id: string, file: string, remove: number[] | null) => invoke<string>("server_repair", { id, file, remove });

export interface ServerWorld {
  name: string;
  /** 正在使用。 */
  active: boolean;
  /** 還沒產生：下次啟動時遊戲才會做。 */
  fresh: boolean;
  /** `mode`、`difficulty` 是遊戲的編號；`played` 是 1970 年起的毫秒數。讀不到的是 `null`。 */
  level: { data_version: number | null; version: string | null; name: string | null; mode: number | null; difficulty: number | null; hardcore: boolean | null; seed: string | null; played: number | null } | null;
  problem: string | null;
}
export interface ServerDeath {
  time: number; player: string; key: string; args: string[]; text: string;
  /** 中文的句子；沒有中文語言檔時是英文原文。 */
  say: string;
  place?: { dimension: string; x: number; y: number; z: number };
}
/** `cpu_ms` 是啟動到現在全部核心加起來的時間；用兩次的差算百分比。 */
export interface ServerUsage { cpu_ms: number; memory: number; cores: number }

export const serverWorlds = (id: string) => invoke<ServerWorld[]>("server_worlds", { id });
export const worldSize = (id: string, world: string) => invoke<number>("server_world_size", { id, world });
export const switchWorld = (id: string, world: string) => invoke<void>("server_world_switch", { id, world });
export const createWorld = (id: string, name: string, settings: Record<string, string>) => invoke<void>("server_world_create", { id, name, settings });
export const importWorld = (id: string, path: string, name: string, progress: Channel<ServerDoing>) => invoke<void>("server_world_import", { id, path, name, progress });
export const deleteWorld = (id: string, world: string) => invoke<void>("server_world_delete", { id, world });
export const serverDeaths = (id: string) => invoke<ServerDeath[]>("server_deaths", { id });
/** 沒有在執行時是 `null`。 */
export const serverUsage = (id: string) => invoke<ServerUsage | null>("server_usage", { id });

/** `after` 是 `null` 時排到最前面。後面的會蓋掉前面的。 */
export type PackAct = { pack: "enable" | "disable"; name: string } | { pack: "move"; name: string; after: string | null };
export interface DataPack {
  name: string; about: string;
  /** 支援這個伺服器的版本；`null` 是看不出來。 */
  fits: boolean | null;
  /** 有世界生成的內容，重新啟動後才生效。 */
  terrain: boolean;
  problem: string | null;
}
export interface ServerPacks {
  world: string; packs: DataPack[]; enabled: string[] | null; pending: PackAct[];
  /** 停用過的，沒有時省略。兩邊都沒有的，下次啟動時遊戲會自己啟用。 */
  disabled?: string[];
}
export interface CheckedPack { sha1: string; id: string; size: number; about: string; fits: boolean | null }
export interface WorldPeek { level: NonNullable<ServerWorld["level"]>; /** 附有資源包，伺服器不會自動給玩家。 */ resources: boolean }

export const serverPacks = (id: string) => invoke<ServerPacks>("server_packs", { id });
export const addPack = (id: string, path: string) => invoke<DataPack>("server_pack_add", { id, path });
/** 停止時記下來，下次啟動後送出。執行中用 `askServer`。 */
export const packLater = (id: string, act: PackAct) => invoke<void>("server_pack_later", { id, act });
/** 不要送出還在等的那一件。 */
export const forgetPack = (id: string, act: PackAct) => invoke<void>("server_pack_forget", { id, act });
export const removePack = (id: string, name: string) => invoke<void>("server_pack_remove", { id, name });
/** 會連到這個網址下載一次，所以按了「檢查」才呼叫。 */
export const checkResourcePack = (id: string, url: string) => invoke<CheckedPack>("server_check_resource", { id, url });
export const setResourcePack = (id: string, pack: { url: string; checked: CheckedPack } | null) =>
  invoke<void>("server_set_resource", { id, url: pack?.url ?? null, sha1: pack?.checked.sha1 ?? null, uuid: pack?.checked.id ?? null });
export const peekWorld = (path: string) => invoke<WorldPeek>("server_peek", { path });

/** 遊戲 jar 裡的檔案，例如 `assetUrl("assets/minecraft/textures/item/apple.png")`。沒有時是 404。 */
export const assetUrl = (path: string, version = "latest") => `http://mcasset.localhost/${encodeURIComponent(version)}/${path}`;

export interface PaperBuild { number: number; stable: boolean }
/** 最新的穩定版；`test` 是比它新的測試版。 */
export interface PaperBuilds { stable: PaperBuild | null; test: PaperBuild | null }
/** 模組或外掛。`missing` 是需要、但是沒有裝的。 */
export interface ServerAddon {
  file: string; enabled: boolean; id: string; name: string; version: string; game: string;
  client_only: boolean; missing: string[]; problem: string | null;
}
/** 下面三個會連到 PaperMC，使用者選了 Paper 才呼叫。 */
export const paperVersions = () => invoke<string[]>("server_paper_versions");
export const paperBuilds = (version: string) => invoke<PaperBuilds>("server_paper_builds", { version });
export const paperNewer = (id: string) => invoke<PaperBuild | null>("server_paper_newer", { id });
export const serverPaperFiles = (id: string) => invoke<string[]>("server_paper_files", { id });
export const openPaperFile = (id: string, file: string) => invoke<void>("server_open_paper_file", { id, file });
export const serverAddons = (id: string) => invoke<ServerAddon[]>("server_addons", { id });
export const addAddons = (id: string, paths: string[]) => invoke<void>("server_addon_add", { id, paths });
export const toggleAddon = (id: string, file: string, on: boolean) => invoke<void>("server_addon_toggle", { id, file, on });
export const removeAddon = (id: string, file: string) => invoke<void>("server_addon_remove", { id, file });
/** 在瀏覽器開啟官方的說明頁；網址由主程式決定。 */
export const showServerPage = (page: "fabric_api" | "paper_migration") => invoke<void>("server_show_page", { page });
