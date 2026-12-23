import { MathUtils } from 'three';

export const cornerTurn = MathUtils.degToRad(9);
export const firstTurn = Math.sin(cornerTurn);

export const easement = (value, within) => Math.max(0, within - Math.abs(value)) ** 2 / (2 * within || 1);
export const larger = (a, b, within = .04 * b) => Math.max(a, b) + easement(a - b, within) / 2;
export const ampler = (a, b) => larger(a, b, .13 * b);
export const setOff = rise => rise < firstTurn ? rise * rise * (2 - rise / firstTurn) / firstTurn : rise;

export const coastTurn = angle => 2 - larger(1, 2 - 2.25 * setOff(Math.abs(Math.sin(angle * .5))), .12);
