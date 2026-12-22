import { sharedRelay } from "../../src/config.js";

export default function handler(req, res) {
  return sharedRelay().push(req, res);
}
