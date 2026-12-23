export type ComputerCommandPayload =
  | { MouseMove: { x: number; y: number } }
  | { MouseClick: { x: number; y: number; button: 'Left' | 'Right' | 'Middle' } }
  | { MouseDoubleClick: { x: number; y: number } }
  | { MouseScroll: { delta_y: number } }
  | { TypeText: { text: string } }
  | { Hotkey: { keys: string[] } };

export interface ParsedComputerCommand {
  label: string;
  command: ComputerCommandPayload;
}

/**
 * Deterministic parser for direct user-typed mouse & keyboard instructions in Chat.
 * Never invoked on untrusted content (web pages, emails, screenshots, or LLM output).
 */
export function parseComputerCommand(rawText: string): ParsedComputerCommand | null {
  const text = rawText.trim();
  if (!text) return null;

  // Scroll up / down (optional step count, default 3 notches * 120)
  const scrollMatch = text.match(/^(?:please\s+)?scroll\s+(up|down)(?:\s+(\d{1,2}))?$/i);
  if (scrollMatch) {
    const dir = scrollMatch[1].toLowerCase();
    const steps = Math.max(1, Math.min(10, scrollMatch[2] ? Number.parseInt(scrollMatch[2], 10) : 3));
    const delta = (dir === 'up' ? 1 : -1) * steps * 120;
    return {
      label: `Scroll ${dir} (${steps} ${steps === 1 ? 'notch' : 'notches'})`,
      command: { MouseScroll: { delta_y: delta } },
    };
  }

  // Move mouse/cursor to X, Y
  const moveMatch = text.match(
    /^(?:please\s+)?move\s+(?:the\s+)?(?:mouse|cursor)\s+(?:to\s+)?(\d{1,5})\s*[, ]\s*(\d{1,5})$/i
  );
  if (moveMatch) {
    const x = Number.parseInt(moveMatch[1], 10);
    const y = Number.parseInt(moveMatch[2], 10);
    return {
      label: `Move mouse to (${x}, ${y})`,
      command: { MouseMove: { x, y } },
    };
  }

  // Double click at X, Y
  const dblMatch = text.match(
    /^(?:please\s+)?double[\s-]click(?:\s+at)?\s+(\d{1,5})\s*[, ]\s*(\d{1,5})$/i
  );
  if (dblMatch) {
    const x = Number.parseInt(dblMatch[1], 10);
    const y = Number.parseInt(dblMatch[2], 10);
    return {
      label: `Double-click at (${x}, ${y})`,
      command: { MouseDoubleClick: { x, y } },
    };
  }

  // Left / right / middle click at X, Y
  const clickMatch = text.match(
    /^(?:please\s+)?(?:(left|right|middle)\s+)?click(?:\s+at)?\s+(\d{1,5})\s*[, ]\s*(\d{1,5})$/i
  );
  if (clickMatch) {
    const btnRaw = (clickMatch[1] || 'left').toLowerCase();
    const button: 'Left' | 'Right' | 'Middle' =
      btnRaw === 'right' ? 'Right' : btnRaw === 'middle' ? 'Middle' : 'Left';
    const x = Number.parseInt(clickMatch[2], 10);
    const y = Number.parseInt(clickMatch[3], 10);
    return {
      label: `${button}-click at (${x}, ${y})`,
      command: { MouseClick: { x, y, button } },
    };
  }

  // Press hotkey (e.g. "press ctrl+l", "press enter", "hotkey alt+tab")
  const keyMatch = text.match(/^(?:please\s+)?(?:press|hotkey|shortcut)\s+([a-z0-9+,\s-]+)$/i);
  if (keyMatch) {
    const keys = keyMatch[1]
      .split(/\+|,|\s+/)
      .map((k) => k.trim())
      .filter(Boolean);
    if (keys.length > 0 && keys.length <= 4) {
      return {
        label: `Press ${keys.join('+')}`,
        command: { Hotkey: { keys } },
      };
    }
  }

  // Type text (e.g. "type hello world" or 'type "hello world"')
  const typeMatch = text.match(/^(?:please\s+)?type\s+(.+)$/i);
  if (typeMatch) {
    let payload = typeMatch[1].trim();
    if (
      payload.length >= 2 &&
      ((payload.startsWith('"') && payload.endsWith('"')) ||
        (payload.startsWith("'") && payload.endsWith("'")))
    ) {
      payload = payload.slice(1, -1);
    }
    if (payload.length > 0) {
      return {
        label: `Type "${payload.slice(0, 40)}${payload.length > 40 ? '...' : ''}"`,
        command: { TypeText: { text: payload } },
      };
    }
  }

  return null;
}
