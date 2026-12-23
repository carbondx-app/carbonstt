/** The list of microphones, used by the Microphone tab and the first setup. */
import { invoke } from "@tauri-apps/api/core";

interface DeviceInfo {
  name: string;
  hostapi: string;
  label: string;
  is_default: boolean;
}

export interface DeviceChoice {
  name: string;
  hostapi: string;
}

/** Parallel to a select's options. */
const choices = new WeakMap<HTMLSelectElement, DeviceChoice[]>();
const SYSTEM_DEFAULT: DeviceChoice = { name: "", hostapi: "" };

/** Fill the select and choose the saved microphone. Returns how many are connected. */
export async function fillDevices(select: HTMLSelectElement): Promise<number> {
  const [devices, config] = await Promise.all([
    invoke<DeviceInfo[]>("list_input_devices"),
    invoke<{ input_device: string; input_device_hostapi: string }>("get_config"),
  ]);
  const name = config.input_device;
  const hostapi = config.input_device_hostapi;
  const list: DeviceChoice[] = [SYSTEM_DEFAULT, ...devices];
  const current = devices.find((d) => d.is_default);
  select.replaceChildren(
    new Option(current ? `System default (now ${current.label})` : "System default"),
    ...devices.map((d) => new Option(d.label)),
  );
  let index = name ? list.findIndex((c) => c.name === name && c.hostapi === hostapi) : 0;
  if (index < 0) {
    // Keep the saved choice visible while the device is unplugged.
    index = list.push({ name, hostapi }) - 1;
    select.add(new Option(`${name} (not connected)`));
  }
  select.selectedIndex = index;
  choices.set(select, list);
  return devices.length;
}

export function chosenDevice(select: HTMLSelectElement): DeviceChoice {
  return choices.get(select)?.[select.selectedIndex] ?? SYSTEM_DEFAULT;
}

/** Save the choice and return the new configuration. */
export async function saveDevice<T>(select: HTMLSelectElement): Promise<T> {
  const { name, hostapi } = chosenDevice(select);
  return invoke<T>("update_behaviour", { patch: { input_device: name, input_device_hostapi: hostapi } });
}
