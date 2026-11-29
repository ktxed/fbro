import type { HashAlgorithm } from "../ws/types";

/** Display names matching the backend `HashAlgorithm::label`. */
export const hashAlgorithmLabel: Record<HashAlgorithm, string> = {
  blake3: "BLAKE3", md5: "MD5", sha1: "SHA-1", sha224: "SHA-224",
  sha256: "SHA-256", sha384: "SHA-384", sha512: "SHA-512",
};
