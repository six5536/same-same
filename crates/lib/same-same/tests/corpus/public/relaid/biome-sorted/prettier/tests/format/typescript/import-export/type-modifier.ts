export type { foo } from 'bar';
export type { B as C } from './a';
export type { A as B, foo, SomeThing };

import type foo from 'bar';
import type { bar, foo as bar, foo } from 'baz';
import type * as foo from './bar';
// this should be treated as a normal import statement
import type from './foo';
import type { SomeThing } from "./some-module.js";

// https://github.com/prettier/prettier/issues/19564
export { type /* comment */ T } from 'foo';

import { type /* comment */ T } from 'foo';

export { /* e1 */ type /* e2 */ T /* e3 */ } from 'foo';

import { /* i1 */ type /* i2 */ T /* i3 */ } from 'foo';

export { /* e1 */ type /* e2 */ T /* e3 */ as /* e4 */ U /* e5 */ } from 'foo';

import { /* i1 */ type /* i2 */ T /* i3 */ as /* i4 */ U /* i5 */ } from 'foo';
