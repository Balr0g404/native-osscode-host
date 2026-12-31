'use strict';

// Terminals and tasks run in their own process group, so that stopping one
// stops what it started too, and nothing outlives the runtime.

const groups = new Set();
let hooked = false;

function killGroup(child, signal) {
  if (!child || !child.pid) return;
  if (process.platform === 'win32') {
    killTree(child);
    return;
  }
  try {
    process.kill(-child.pid, signal);
  } catch {
    try {
      child.kill(signal);
    } catch {
      // already gone
    }
  }
}

// Windows has no process groups to signal: taskkill /T ends the process and
// every process it started. It is synchronous, so it also works while the
// runtime exits.
function killTree(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  try {
    require('child_process').spawnSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], {
      stdio: 'ignore',
      windowsHide: true,
    });
  } catch {
    // taskkill is missing: the direct child at least
  }
  try {
    child.kill();
  } catch {
    // already gone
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
