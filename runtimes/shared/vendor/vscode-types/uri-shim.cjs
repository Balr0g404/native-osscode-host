'use strict';
// Stands in for VS Code's `base/common/uri` inside the bundle.
const { URI } = require('vscode-uri');
module.exports = {
  URI,
  isUriComponents: (thing) => !!thing && typeof thing.scheme === 'string',
};
