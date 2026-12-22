import { sharedRelay } from "../../../src/push/config.js";

export default function handler(req, res) {
  return sharedRelay().push(req, res);
}
