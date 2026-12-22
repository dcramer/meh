import { sharedRelay } from "../../../src/push/config.js";

export default function handler(req, res) {
  return sharedRelay().pass(req, res);
}
