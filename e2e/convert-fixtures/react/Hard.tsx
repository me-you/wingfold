import { Component } from "react";
import { useQuery } from "@tanstack/react-query";

function useTodos() {
  return useQuery({ queryKey: ["todos"] });
}

export class Old extends Component {
  render() {
    return <p>old</p>;
  }
}

export default function Hard() {
  const todos = useTodos();
  return <div dangerouslySetInnerHTML={{ __html: "<b>x</b>" }} />;
}
