// React 19, written like js-framework-benchmark's keyed react-hooks entry: useReducer + memo rows.
import { memo, useReducer } from "react";
import { createRoot } from "react-dom/client";
import { buildData } from "../../../shared/data.js";

const initial = { data: [], selected: 0 };

function reducer(state, action) {
  const { data, selected } = state;
  switch (action.type) {
    case "RUN":
      return { data: buildData(1000), selected: 0 };
    case "RUN_LOTS":
      return { data: buildData(10000), selected: 0 };
    case "ADD":
      return { data: data.concat(buildData(1000)), selected };
    case "UPDATE": {
      const d = data.slice();
      for (let i = 0; i < d.length; i += 10) d[i] = { id: d[i].id, label: d[i].label + " !!!" };
      return { data: d, selected };
    }
    case "CLEAR":
      return { data: [], selected: 0 };
    case "SWAP_ROWS": {
      if (data.length <= 998) return state;
      const d = data.slice();
      const t = d[1];
      d[1] = d[998];
      d[998] = t;
      return { data: d, selected };
    }
    case "REMOVE": {
      const i = data.findIndex((r) => r.id === action.id);
      return { data: [...data.slice(0, i), ...data.slice(i + 1)], selected };
    }
    case "SELECT":
      return { data, selected: action.id };
  }
  return state;
}

const Row = memo(
  ({ item, selected, dispatch }) => (
    <tr className={selected ? "danger" : ""}>
      <td className="col-md-1">{item.id}</td>
      <td className="col-md-4">
        <a onClick={() => dispatch({ type: "SELECT", id: item.id })}>{item.label}</a>
      </td>
      <td className="col-md-1">
        <a onClick={() => dispatch({ type: "REMOVE", id: item.id })}>
          <span className="glyphicon glyphicon-remove" aria-hidden="true" />
        </a>
      </td>
      <td className="col-md-6" />
    </tr>
  ),
  (a, b) => a.selected === b.selected && a.item === b.item,
);

const Button = ({ id, cb, title }) => (
  <div className="col-sm-6 smallpad">
    <button type="button" className="btn btn-primary btn-block" id={id} onClick={cb}>
      {title}
    </button>
  </div>
);

const Jumbotron = memo(
  ({ dispatch }) => (
    <div className="jumbotron">
      <div className="row">
        <div className="col-md-6"><h1>React</h1></div>
        <div className="col-md-6">
          <div className="row">
            <Button id="run" title="Create 1,000 rows" cb={() => dispatch({ type: "RUN" })} />
            <Button id="runlots" title="Create 10,000 rows" cb={() => dispatch({ type: "RUN_LOTS" })} />
            <Button id="add" title="Append 1,000 rows" cb={() => dispatch({ type: "ADD" })} />
            <Button id="update" title="Update every 10th row" cb={() => dispatch({ type: "UPDATE" })} />
            <Button id="clear" title="Clear" cb={() => dispatch({ type: "CLEAR" })} />
            <Button id="swaprows" title="Swap Rows" cb={() => dispatch({ type: "SWAP_ROWS" })} />
          </div>
        </div>
      </div>
    </div>
  ),
  () => true,
);

function Main() {
  const [{ data, selected }, dispatch] = useReducer(reducer, initial);
  return (
    <div className="container">
      <Jumbotron dispatch={dispatch} />
      <table className="table table-hover table-striped test-data">
        <tbody>
          {data.map((item) => (
            <Row key={item.id} item={item} selected={selected === item.id} dispatch={dispatch} />
          ))}
        </tbody>
      </table>
      <span className="preloadicon glyphicon glyphicon-remove" aria-hidden="true" />
    </div>
  );
}

createRoot(document.getElementById("main")).render(<Main />);
