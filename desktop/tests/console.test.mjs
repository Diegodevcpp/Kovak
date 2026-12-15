import assert from 'node:assert/strict'
import test from 'node:test'
import { LogBook } from '../src/domain/console.ts'

const line = text => ({ source: 'stdout', text })

test('large output bursts retain only the newest records with correct filter counts', () => {
  const book = new LogBook(3)
  book.capture([line('start')], 'play', 'first')
  book.capture([line('one'), line('DXIL compiling'), line('three'), line('PROGRESS 1')], 'play', 'second')
  assert.deepEqual(book.snapshot().map(x => x.text), ['DXIL compiling', 'three', 'PROGRESS 1'])
  assert.deepEqual(book.counts(), { all: 3, game: 1, shaders: 2 })
  assert.deepEqual(book.filtered('game').map(x => x.text), ['three'])
})

test('clear and caller-side array edits do not corrupt later captures', () => {
  const book = new LogBook(3)
  book.capture([line('first')], 'shaders', 'now')
  book.snapshot().pop()
  assert.equal(book.size, 1)
  book.clear()
  book.capture([line('new session')], 'play', 'later')
  assert.deepEqual(book.counts(), { all: 1, game: 1, shaders: 0 })
  assert.equal(book.snapshot()[0].timestamp, 'later')
  assert.throws(() => new LogBook(0), RangeError)
})
