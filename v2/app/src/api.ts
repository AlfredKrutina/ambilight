const BASE = "http://127.0.0.1:17820";

export type Status = {
  power: boolean;
  brightness: number;
  devices: number;
  activity: string;
  profile?: string;
  ema_ms?: number;
  governor: string;
  hz?: number;
  performance?: string;
  auto_switch?: boolean;
  engine_ram_mb: number;
  engine_cpu_pct: number;
  sim: boolean;
  ha_online?: boolean;
  ui_mode?: string;
  scene?: string;
  color?: [number, number, number] | number[];
  kelvin?: number;
  auto_paused?: boolean;
  active_owner?: string;
  epoch?: number;
  legacy?: boolean;
  rssi?: number | null;
  ip?: string | null;
  transport?: string | null;
  rtt_ms?: number | null;
  selected?: string | null;
  fw?: string | null;
  rx_fps?: number | null;
  dropped_seq?: number | null;
  crc_err?: number | null;
  late_frames?: number | null;
  max_gap_ms?: number | null;
  led_backend?: string | null;
  kbps?: number | null;
  avg_packet_bytes?: number | null;
  tx_fps?: number | null;
  delta_ratio?: number | null;
  capture_fps?: number | null;
  capture_ms?: number | null;
  map_ms?: number | null;
  send_ms?: number | null;
  engine_version?: string | null;
  last_drop_reason?: string | null;
  music_energy?: number | null;
  music_profile?: string | null;
  light_profile?: string | null;
  stream_mode?: string | null;
  lut_rect_count?: number | null;
  active_transport?: string | null;
  capture_error?: string | null;
  hw_static_test?: boolean;
  hw_static_test_left_ms?: number | null;
};

export type Device = {
  id: string | [string] | { 0?: string };
  legacy_id?: string | null;
  display_name?: string | null;
  ip?: string | null;
  fw: string;
  led_count: number;
  led_count_pending?: boolean;
  rssi: number | null;
  v2: boolean;
  transport: string;
  usb_path?: string | null;
  rtt_ms?: number | null;
  needs_update?: boolean;
};

export function ledCountOrUnset(n: number | null | undefined): number | null {
  if (n == null || n < 1 || n > 1000) return null;
  return n;
}

export function lampTitle(d: Device): string {
  const name = d.display_name?.trim();
  return name ? name : deviceId(d);
}

export type ScanLamp = Device & {
  saved?: boolean;
};

export type HaConfig = {
  url: string;
  entity: string;
  token_set: boolean;
  configured: boolean;
};

export type SideMargin = { offset_pct: number; depth_pct: number };
export type ScanMargins = { top: SideMargin; right: SideMargin; bottom: SideMargin; left: SideMargin };
export type LedRect = { monitor_stable_id: string; x: number; y: number; w: number; h: number };

export const DEFAULT_MARGINS: ScanMargins = {
  top: { offset_pct: 0, depth_pct: 8 },
  right: { offset_pct: 0, depth_pct: 8 },
  bottom: { offset_pct: 0, depth_pct: 8 },
  left: { offset_pct: 0, depth_pct: 8 },
};

export type AppConfig = {
  ha_url: string;
  ha_entity: string;
  ha_token_set: boolean;
  manual_ip: string;
  startup_mode: string;
  capture: string;
  brightness_cap: number;
  wake: string;
  start_with_windows: boolean;
  start_minimized: boolean;
  auto_switch: boolean;
  performance: string;
  debug_color_log?: boolean;
};

export function deviceId(d: Device): string {
  if (typeof d.id === "string") return d.id;
  if (Array.isArray(d.id)) return String(d.id[0] ?? "");
  if (d.id && typeof d.id === "object" && "0" in d.id) return String(d.id[0] ?? "");
  return "device";
}

async function req<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${BASE}${path}`, {
    headers: { "Content-Type": "application/json" },
    ...init,
  });
  if (!res.ok) throw new Error(`${path} ${res.status}`);
  return res.json() as Promise<T>;
}

export const api = {
  status: () => req<Status>("/api/status"),
  devices: () => req<Device[]>("/api/devices"),
  scanLamps: (ip?: string) =>
    req<{ ok: boolean; lamps: ScanLamp[] }>("/api/devices/scan", {
      method: "POST",
      body: JSON.stringify({ ip: ip || undefined }),
    }),
  addLamp: (id: string) =>
    req<{ ok: boolean; id?: string; error?: string }>("/api/devices/add", {
      method: "POST",
      body: JSON.stringify({ id }),
    }),
  monitors: () =>
    req<
      {
        monitor_stable_id: string;
        logical_x?: number;
        logical_y?: number;
        logical_w: number;
        logical_h: number;
        physical_w_mm?: number;
        physical_h_mm?: number;
        rotation?: string;
      }[]
    >("/api/monitors"),
  layout: () => req<unknown[]>("/api/layout"),
  saveLayout: (strips: unknown) =>
    req<{ ok: boolean }>("/api/layout", { method: "POST", body: JSON.stringify(strips) }),
  power: (on: boolean) => req("/api/power", { method: "POST", body: JSON.stringify({ on }) }),
  brightness: (v: number) =>
    req("/api/brightness", { method: "POST", body: JSON.stringify({ v: Math.max(0, Math.min(100, Math.round(v))) }) }),
  musicEnergy: (v: number) =>
    req("/api/music-energy", { method: "POST", body: JSON.stringify({ v: Math.max(0, Math.min(100, Math.round(v))) }) }),
  musicProfile: (profile: string) =>
    req("/api/music-profile", { method: "POST", body: JSON.stringify({ profile }) }),
  lightProfile: (profile: string) =>
    req<{ ok: boolean; color?: number[]; kelvin?: number }>("/api/light-profile", {
      method: "POST",
      body: JSON.stringify({ profile }),
    }),
  streamMode: (mode: "auto" | "full") =>
    req("/api/stream-mode", { method: "POST", body: JSON.stringify({ mode }) }),
  mode: (mode: string) => req("/api/mode", { method: "POST", body: JSON.stringify({ mode }) }),
  scene: (scene: string) => req("/api/scene", { method: "POST", body: JSON.stringify({ scene }) }),
  color: (r: number, g: number, b: number, kelvin?: number) =>
    req("/api/color", { method: "POST", body: JSON.stringify({ r, g, b, kelvin }) }),
  select: (id: string) => req("/api/select", { method: "POST", body: JSON.stringify({ id }) }),
  override: (on: boolean) => req("/api/override", { method: "POST", body: JSON.stringify({ on }) }),
  wizard: (on: boolean) => req("/api/wizard", { method: "POST", body: JSON.stringify({ on }) }),
  performance: (mode: string) =>
    req("/api/performance", { method: "POST", body: JSON.stringify({ mode }) }),
  reconnect: () => req("/api/reconnect", { method: "POST", body: "{}" }),
  setLedCount: (id: string, count: number) =>
    req<{ ok: boolean; led_count?: number; pending_sync?: boolean }>("/api/devices/led-count", {
      method: "POST",
      body: JSON.stringify({ id, count }),
    }),
  saveSetup: (body: { id: string; count: number; name?: string; strips?: unknown }) =>
    req<{ ok: boolean; led_count?: number; pending_sync?: boolean }>("/api/devices/setup", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  rename: (id: string, name: string) =>
    req<{ ok: boolean }>("/api/devices/rename", {
      method: "POST",
      body: JSON.stringify({ id, name }),
    }),
  identify: (id: string) =>
    req<{ ok: boolean }>("/api/devices/identify", {
      method: "POST",
      body: JSON.stringify({ id }),
    }),
  calibrate: (id: string, count: number) =>
    req<{ ok: boolean }>("/api/devices/calibrate", {
      method: "POST",
      body: JSON.stringify({ id, count }),
    }),
  preview: (body: {
    id?: string;
    on: boolean;
    mode?: "count" | "layout" | "corner";
    count?: number;
    pin?: number;
    chase?: number;
    chase_on?: boolean;
    wrap?: boolean;
  }) =>
    req<{ ok: boolean }>("/api/wizard/preview", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  removeLamp: (id: string) =>
    req<{ ok: boolean }>("/api/devices/remove", {
      method: "POST",
      body: JSON.stringify({ id }),
    }),
  haConfig: () => req<HaConfig>("/api/ha/config"),
  saveHa: (url: string, token: string | undefined, entity?: string) =>
    req("/api/ha/config", {
      method: "POST",
      body: JSON.stringify({ url, token, entity }),
    }),
  testHa: (url: string, token: string | undefined, entity?: string) =>
    req<{ ok: boolean; error?: string }>("/api/ha/test", {
      method: "POST",
      body: JSON.stringify({ url, token, entity }),
    }),
  config: () => req<{ config: AppConfig; log_path: string; config_path: string }>("/api/config"),
  saveConfig: (config: AppConfig) =>
    req("/api/config", { method: "POST", body: JSON.stringify(config) }),
  otaInfo: () =>
    req<{
      bin_found: boolean;
      path?: string | null;
      plan: { fits: boolean; binary_bytes: number; slot_bytes: number; usb_fallback: boolean };
      lan_ip?: string | null;
      http_port: number;
    }>("/api/legacy/ota-info"),
  scanMargins: () =>
    req<{
      ok: boolean;
      margins: Record<string, ScanMargins>;
      monitors: Record<string, { margins: ScanMargins; logical_w: number; logical_h: number; logical_x: number; logical_y: number }>;
    }>("/api/scan-margins"),
  saveScanMargins: (monitor_stable_id: string, margins: ScanMargins) =>
    req<{ ok: boolean; margins: ScanMargins }>("/api/scan-margins", {
      method: "POST",
      body: JSON.stringify({ monitor_stable_id, margins }),
    }),
  resetScanMargins: (monitor_stable_id: string) =>
    req<{ ok: boolean }>("/api/scan-margins/reset", {
      method: "POST",
      body: JSON.stringify({ monitor_stable_id }),
    }),
  scanPreview: () =>
    req<{ ok: boolean; colors: [number, number, number][]; lut: { leds: { rect?: LedRect | null }[] } }>(
      "/api/scan-preview",
    ),
  capturePause: (paused: boolean) =>
    req<{ ok: boolean }>("/api/capture/pause", { method: "POST", body: JSON.stringify({ paused }) }),
  overlay: (body: { on?: boolean; highlight?: string; led_dots?: boolean }) =>
    req<{ ok: boolean; on: boolean; affinity_ok: boolean; hwnds: number; warning?: string | null }>(
      "/api/overlay",
      { method: "POST", body: JSON.stringify(body) },
    ),
  overlayStatus: () =>
    req<{ on: boolean; affinity_ok: boolean; hwnds: number; warning?: string | null }>("/api/overlay"),
  hwStaticTest: () =>
    req<{ ok: boolean; error?: string; duration_ms?: number; color?: [number, number, number] }>(
      "/api/hw/static-test",
      { method: "POST", body: JSON.stringify({}) },
    ),
  legacyOta: (id?: string) =>
    req<{
      ok: boolean;
      status: string;
      usb_fallback: boolean;
      bytes: number;
      slot_bytes: number;
      url?: string | null;
      ip?: string | null;
      message: string;
      ota_ok?: string | null;
    }>("/api/legacy/ota", { method: "POST", body: JSON.stringify({ id }) }),
};
