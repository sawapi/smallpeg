// The script createWorker() of smallpeg/from-jxl/worker starts: the browser
// build of smallpeg/from-jxl, served over the protocol in protocol.mts. Not
// an entry point of its own.

import * as web from "./from-jxl-web.mjs";
import { fromJxlNames, type Port, serveFns } from "./protocol.mjs";

serveFns(self as unknown as Port, web, (wasm) => web.init(wasm as never), fromJxlNames);
