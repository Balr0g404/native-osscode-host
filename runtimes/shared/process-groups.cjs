'use strict';

// Terminals and tasks run in their own process group, so that stopping one
// stops what it started too, and nothing outlives the runtime.

const groups = new Set();
let hooked = false;

function killGroup(child, signal) {
  if (!child || !child.pid) return;
  try {
    if (process.platform !== 'win32') process.kill(-child.pid, signal);
    else child.kill(signal);
  } catch {
    try {
      child.kill(signal);
    } catch {
      // already gone
    }
  }
}

function trackGroup(child) {
  groups.add(child);
  child.once('close', () => groups.delete(child));
  if (!hooked) {
    hooked = true;
    process.on('exit', () => {
      for (const each of groups) killGroup(each, 'SIGKILL');
    });
  }
}

module.exports = { killGroup, trackGroup };
