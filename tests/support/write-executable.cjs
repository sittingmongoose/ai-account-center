const { execFileSync } = require('node:child_process');
const { join } = require('node:path');

module.exports = function writeExecutable(path, contents, mode) {
  execFileSync('/bin/sh', [join(__dirname, 'write-executable.sh'), path, mode.toString(8)], {
    input: contents,
  });
};
