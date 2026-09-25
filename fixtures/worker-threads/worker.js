'use strict';

const { parentPort } = require('worker_threads');

parentPort.postMessage('worker thread says hi');
