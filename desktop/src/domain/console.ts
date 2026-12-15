import type { LogFilter, LogLine, ProcessKind, StoredLogLine } from '../types'

/** Owns captured output independently of the DOM and native transport. */
export class LogBook {
  private entries: StoredLogLine[] = []
  readonly capacity: number

  constructor(capacity = 8000) {
    if (!Number.isInteger(capacity) || capacity < 1) throw new RangeError('Log capacity must be a positive integer')
    this.capacity = capacity
  }

  get size(): number { return this.entries.length }
  snapshot(): StoredLogLine[] { return this.entries.slice() }
  clear(): void { this.entries = [] }

  capture(lines: readonly LogLine[], kind: ProcessKind | undefined, timestamp: string): StoredLogLine[] {
    const captured = lines.map(line => ({
      ...line,
      category: kind === 'shaders' || /^(?:PROGRESS |programs\s+\d+|containers\s+\d+|DXIL\s+|replaced\s+\d+)/i.test(line.text.trim())
        ? 'shaders' as const : 'game' as const,
      timestamp,
    }))
    // Oversized bursts never allocate an extra unbounded retained buffer.
    if (captured.length >= this.capacity) this.entries = captured.slice(-this.capacity)
    else this.entries = [...this.entries.slice(Math.max(0, this.entries.length + captured.length - this.capacity)), ...captured]
    return captured
  }

  filtered(filter: LogFilter): StoredLogLine[] {
    return filter === 'all' ? this.snapshot() : this.entries.filter(line => line.category === filter)
  }

  counts(): { all: number; game: number; shaders: number } {
    let shaders = 0
    for (const line of this.entries) if (line.category === 'shaders') shaders++
    return { all: this.entries.length, game: this.entries.length - shaders, shaders }
  }
}
