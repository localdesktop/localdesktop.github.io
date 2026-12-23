import React from "react";
import type { Props } from "@theme/BlogPostItems";
import Posts, { type Post } from "@site/src/components/posts";

export default function BlogPostItems({ items }: Props) {
  return <Posts posts={items.map(({ content }) => content.metadata as Post)} />;
}
